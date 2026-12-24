use crate::{
    model::{Confirmation, Snapshot, Vendor},
    sounds::{self, AlertSound},
};
use serde::{Deserialize, Serialize};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alert {
    pub id: String,
    pub targets: Vec<String>,
    pub condition: Condition,
    pub triggered: Option<Trigger>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Condition {
    AnyFree,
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
    pub fn label(&self) -> &'static str {
        match self {
            Self::AnyFree => "Any free accelerator",
        }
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
    pub(super) fn new(targets: Vec<String>) -> std::io::Result<Self> {
        use ring::rand::{SystemRandom, generate};
        let bytes = generate(&SystemRandom::new())
            .map_err(|_| std::io::Error::other("Cannot assign alert ID"))?;
        Ok(Self {
            id: format!("{:032x}", u128::from_be_bytes(bytes.expose())),
            targets,
            condition: Condition::AnyFree,
            triggered: None,
        })
    }

    pub fn armed(&self, alias: &str) -> bool {
        self.targets == [alias] && self.waiting_default()
    }

    pub(super) fn waiting_default(&self) -> bool {
        self.triggered.is_none() && self.condition == Condition::AnyFree
    }

    pub(super) fn watches(&self, alias: &str) -> bool {
        self.triggered.is_none() && self.targets.iter().any(|target| target == alias)
    }

    pub(super) fn observe(
        &self,
        host: &Snapshot,
        confirmation: &mut Confirmation,
    ) -> Option<Trigger> {
        // A replacement SSH destination starts a new stream under the same alias.
        if host.starts_sequence {
            *confirmation = Confirmation::default();
        }
        let now = OffsetDateTime::now_utc();
        match self.condition {
            Condition::AnyFree if confirmation.observe_at(Some(host), now) => Some(Trigger {
                at: now.format(&Rfc3339).ok()?,
                alias: host.alias.clone(),
                devices: host
                    .gpus
                    .iter()
                    .filter(|gpu| gpu.idle())
                    .map(|gpu| AlertDevice {
                        vendor: gpu.id.vendor,
                        id: gpu.index.clone(),
                    })
                    .collect(),
            }),
            _ => None,
        }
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
    let _ = std::thread::Builder::new().spawn(move || {
        let _ = notify_rust::Notification::new()
            .summary("Fleetop")
            .body(&message)
            .show();
    });
}
