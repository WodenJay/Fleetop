use super::document::{Document, Settings};
use crate::{
    filter::Filter,
    model::{Confirmation, Snapshot, Vendor},
    sounds::{self, AlertSound},
};
use serde::{Deserialize, Serialize};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertState {
    Waiting,
    Paused,
    Triggered,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alert {
    pub id: String,
    pub targets: AlertTarget,
    pub condition: Condition,
    pub triggered: Option<Trigger>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertTarget {
    AllVisible,
    Group(String),
    // Keep existing fixed selections readable in settings and CLI JSON.
    #[serde(untagged)]
    Fixed(Vec<String>),
}

impl AlertTarget {
    pub fn label(&self) -> String {
        match self {
            Self::AllVisible => "All visible hosts".into(),
            Self::Group(name) => format!("Group: {name}"),
            Self::Fixed(aliases) => format!("Fixed: {}", aliases.join(", ")),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Condition {
    AnyFree,
    Matching {
        vendor: Option<Vendor>,
        model: Option<String>,
        min_count: Option<std::num::NonZeroUsize>,
        min_memory_mib: Option<std::num::NonZeroU64>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trigger {
    pub at: String,
    pub alias: String,
    pub devices: Vec<AlertDevice>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertDevice {
    pub vendor: Vendor,
    pub id: String,
}

impl Condition {
    pub fn from_filter(filter: Filter) -> Self {
        let Filter {
            vendor,
            model,
            min_count,
            min_memory_mib,
            ..
        } = filter;
        if vendor.is_none() && model.is_none() && min_count.is_none() && min_memory_mib.is_none() {
            return Self::AnyFree;
        }
        Self::Matching {
            vendor,
            model,
            min_count,
            min_memory_mib: min_memory_mib.and_then(std::num::NonZeroU64::new),
        }
    }

    fn filter(&self) -> Filter {
        match self {
            Self::AnyFree => Filter::default(),
            Self::Matching {
                vendor,
                model,
                min_count,
                min_memory_mib,
            } => Filter {
                vendor: *vendor,
                model: model.clone(),
                min_count: *min_count,
                min_memory_mib: min_memory_mib.map(|n| n.get()),
                ..Default::default()
            },
        }
    }

    pub fn label(&self) -> String {
        let Self::Matching {
            vendor,
            model,
            min_count,
            min_memory_mib,
        } = self
        else {
            return "Any free accelerator".into();
        };
        let mut parts = vec![format!(
            "At least {} free",
            min_count.map_or(1, |n| n.get())
        )];
        if let Some(vendor) = vendor {
            parts.push(vendor.label().into());
        }
        if let Some(model) = model {
            parts.push(format!("Model contains {model}"));
        }
        if let Some(mib) = min_memory_mib {
            parts.push(if mib.get() % 1024 == 0 {
                format!("{} GiB remaining each", mib.get() / 1024)
            } else {
                format!("{mib} MiB remaining each")
            });
        }
        parts.join(" · ")
    }
}

impl Trigger {
    pub fn device_labels(&self) -> String {
        self.devices
            .iter()
            .map(|device| device.vendor.device_label(&device.id))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

impl Alert {
    pub(super) fn new(targets: AlertTarget, condition: Condition) -> std::io::Result<Self> {
        use ring::rand::{SystemRandom, generate};
        let bytes = generate(&SystemRandom::new())
            .map_err(|_| std::io::Error::other("Cannot assign alert ID"))?;
        Ok(Self {
            id: format!("{:032x}", u128::from_be_bytes(bytes.expose())),
            targets,
            condition,
            triggered: None,
        })
    }

    pub fn state(&self, gpu_enabled: bool) -> AlertState {
        if self.triggered.is_some() {
            AlertState::Triggered
        } else if gpu_enabled {
            AlertState::Waiting
        } else {
            AlertState::Paused
        }
    }

    pub fn armed(&self, alias: &str) -> bool {
        self.triggered.is_none()
            && matches!(&self.targets, AlertTarget::Fixed(aliases) if aliases == &[alias])
            && self.condition == Condition::AnyFree
    }

    pub(super) fn watches(&self, alias: &str, settings: &Settings) -> bool {
        let organization = &settings.organization;
        settings.monitoring().gpu()
            && self.triggered.is_none()
            && !organization.hidden.contains(alias)
            && match &self.targets {
                AlertTarget::AllVisible => true,
                AlertTarget::Group(name) => organization.original_group(alias) == name,
                AlertTarget::Fixed(aliases) => aliases.iter().any(|target| target == alias),
            }
    }

    fn observe(
        &self,
        host: &Snapshot,
        confirmation: &mut Confirmation,
        now: OffsetDateTime,
    ) -> Option<Trigger> {
        let filter = self.condition.filter();
        let devices = filter.on(host, "").availability().devices;
        if !confirmation.observe_at((!devices.is_empty()).then_some(host), now) {
            return None;
        }
        Some(Trigger {
            at: now.format(&Rfc3339).ok()?,
            alias: host.alias.clone(),
            devices: devices
                .into_iter()
                .map(|gpu| AlertDevice {
                    vendor: gpu.id.vendor,
                    id: gpu.index.clone(),
                })
                .collect(),
        })
    }
}

#[derive(Default)]
pub(super) struct Confirmations {
    streaks: std::collections::HashMap<(String, String), Confirmation>,
}

impl Confirmations {
    pub(super) fn reset(&mut self, alias: &str) {
        self.retain_active(|target| target != alias);
    }

    pub(super) fn retain_active(&mut self, active: impl Fn(&String) -> bool) {
        self.streaks.retain(|(_, alias), _| active(alias));
    }

    pub(super) fn reconcile(&mut self, previous: &Document, next: &Document) {
        self.streaks.retain(|(id, alias), _| {
            next.settings.ignored.get(alias) == previous.settings.ignored.get(alias)
                && next
                    .alerts
                    .iter()
                    .any(|alert| alert.id == *id && alert.watches(alias, &next.settings))
        });
    }

    pub(super) fn observe(
        &mut self,
        document: &Document,
        host: &Snapshot,
        now: OffsetDateTime,
    ) -> Option<(Document, usize)> {
        let mut next = None;
        let mut count = 0;
        for (index, alert) in document.alerts.iter().enumerate() {
            if !alert.watches(&host.alias, &document.settings) {
                continue;
            }
            let key = (alert.id.clone(), host.alias.clone());
            if let Some(trigger) = alert.observe(host, self.streaks.entry(key).or_default(), now) {
                next.get_or_insert_with(|| document.clone()).alerts[index].triggered =
                    Some(trigger);
                count += 1;
            }
        }
        next.map(|doc| (doc, count))
    }
}

#[test]
fn cpu_restart_preserves_a_pair_but_connection_loss_breaks_it() {
    let mut document = Document::open(Default::default()).unwrap();
    document
        .alerts
        .push(Alert::new(AlertTarget::AllVisible, Condition::AnyFree).unwrap());
    let mut host = crate::monitor::sample_frame(b"@fleetop:gpu\n0,H100,0,0,81920\n@fleetop:gpu-status 0\n@fleetop:process\ngpu 0\n@fleetop:end\n");
    let mut evidence = Confirmations::default();
    let start = OffsetDateTime::UNIX_EPOCH;
    let mut sample = |evidence: &mut Confirmations, doc: &Document, seconds| {
        let now = start + time::Duration::seconds(seconds);
        host.last_seen = Some(now);
        evidence.observe(doc, &host, now).is_some()
    };
    assert!(!sample(&mut evidence, &document, 0));
    evidence.reset("train");
    assert!(!sample(&mut evidence, &document, 5));
    let mut gpu_only = document.clone();
    gpu_only.settings.monitoring = Some(super::Monitoring::GpuOnly);
    evidence.reconcile(&document, &gpu_only);
    assert!(sample(&mut evidence, &gpu_only, 10));
}

pub(super) fn deliver(alias: &str, sound: AlertSound) {
    if let Some(home) = super::home() {
        use std::io::Write;
        if let Ok(mut log) = std::fs::File::options()
            .create(true)
            .append(true)
            .open(home.join("notifications"))
        {
            let _ = writeln!(log, "{alias} {sound:?}");
        }
        return;
    }
    sounds::play(sound);
    notify(format!("A device is free on {alias}."));
}

pub(super) fn notify(message: String) {
    if super::home().is_some() {
        return;
    }
    let _ = std::thread::Builder::new().spawn(move || {
        let _ = notify_rust::Notification::new()
            .summary("Fleetop")
            .body(&message)
            .show();
    });
}
