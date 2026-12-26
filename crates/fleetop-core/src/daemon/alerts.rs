use crate::{
    filter::Filter,
    model::{Confirmation, Snapshot, Vendor},
    settings::Organization,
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

    pub(super) fn watches(&self, alias: &str, organization: &Organization) -> bool {
        self.triggered.is_none()
            && !organization.hidden.contains(alias)
            && match &self.targets {
                AlertTarget::AllVisible => true,
                AlertTarget::Group(name) => organization.original_group(alias) == name,
                AlertTarget::Fixed(aliases) => aliases.iter().any(|target| target == alias),
            }
    }

    pub(super) fn observe(
        &self,
        host: &Snapshot,
        confirmation: &mut Confirmation,
    ) -> Option<Trigger> {
        if host.after_incomplete_frame {
            *confirmation = Confirmation::default();
        }
        let now = OffsetDateTime::now_utc();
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
