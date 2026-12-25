use crate::{
    model::{DeviceId, Sample, Snapshot, Vendor},
    settings::Note,
};
use serde::{Deserialize, Serialize};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

#[derive(Serialize, Deserialize)]
pub struct Inspection {
    pub cores: Option<u32>,
    pub load: Option<f32>,
    pub uptime_seconds: Option<u64>,
    pub logged_in: Option<Vec<String>>,
    pub note: Option<String>,
    pub note_updated_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub history: Option<History>,
}

impl Inspection {
    pub(super) fn new(
        host: &Snapshot,
        current: bool,
        note: Option<&Note>,
        history_at: Option<OffsetDateTime>,
    ) -> Self {
        let live = current.then_some(host);
        Self {
            history: history_at.map(|now| History::new(host, now, current)),
            cores: live.and_then(|h| h.cores),
            load: live.and_then(|h| h.load),
            uptime_seconds: live.and_then(|h| h.uptime_secs),
            logged_in: live.and_then(|h| h.logged_in.clone()),
            note: note.map(|n| n.text.clone()),
            note_updated_at: note.and_then(|n| {
                OffsetDateTime::from_unix_timestamp(n.updated)
                    .ok()?
                    .format(&Rfc3339)
                    .ok()
            }),
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct History {
    pub cpu_percent: Vec<Point>,
    pub devices: Vec<DeviceHistory>,
}

#[derive(Serialize, Deserialize)]
pub struct Point {
    pub timestamp: String,
    pub value: Option<f32>,
}

#[derive(Serialize, Deserialize)]
pub struct DeviceHistory {
    pub vendor: Vendor,
    pub physical: String,
    pub id: Option<String>,
    pub utilization_percent: Vec<Point>,
    pub memory_percent: Vec<Point>,
}

impl History {
    fn new(host: &Snapshot, now: OffsetDateTime, current: bool) -> Self {
        // No new frame trims the stored charts while a connection is down.
        let series = |samples: &[Sample]| {
            samples
                .iter()
                .filter(|s| s.at <= now && now - s.at < Sample::WINDOW)
                .map(|s| Point {
                    timestamp: s.at.format(&Rfc3339).unwrap(),
                    value: s.value,
                })
                .collect::<Vec<_>>()
        };
        let cpu_percent = series(&host.cpu_history);
        let mut devices = Vec::new();
        let mut add = |key: &DeviceId, id, utilization: &[Sample], memory: &[Sample]| {
            // A reconnect can insert a gap in just one of the two series.
            let utilization_percent = series(utilization);
            let memory_percent = series(memory);
            if !utilization_percent.is_empty() || !memory_percent.is_empty() {
                devices.push(DeviceHistory {
                    vendor: key.vendor,
                    physical: key.physical.clone(),
                    id,
                    utilization_percent,
                    memory_percent,
                });
            }
        };
        for gpu in &host.gpus {
            add(
                &gpu.id,
                current.then(|| gpu.index.clone()),
                &gpu.utilization_history,
                &gpu.memory_history,
            );
        }
        for chart in &host.absent_charts {
            add(&chart.id, None, &chart.utilization, &chart.memory);
        }
        Self {
            cpu_percent,
            devices,
        }
    }
}
