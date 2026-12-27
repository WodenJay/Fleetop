use super::{Period, Range};
use serde::Serialize;
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum View {
    #[default]
    Me,
    Fleet,
    Leaderboard,
    Monitoring,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub view: View,
    pub period: Period,
    pub offset: i32,
    pub server: Option<String>,
    pub group: Option<String>,
    pub model: Option<String>,
    pub user: Option<String>,
    pub free_cards: u32,
}

#[derive(Clone, Debug, Default, Serialize, serde::Deserialize)]
pub struct Metric {
    pub mean: f64,
    pub peak: f64,
    pub seconds: u64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Totals {
    pub seconds: u64,
    pub card_seconds: u64,
    pub shared_seconds: u64,
    pub exclusive_seconds: u64,
    pub active_days: usize,
    pub peak: u32,
    pub observed_seconds: u64,
    pub coverage: f64,
    pub history_truncated: bool,
    pub idle_seconds: u64,
    pub unknown_seconds: u64,
    pub upload: u64,
    pub download: u64,
    pub interruptions: u64,
    pub cpu: Metric,
    pub utilization: Metric,
    pub memory_mib: Metric,
    pub temperature_c: Metric,
    pub power_w: Metric,
    pub energy_kwh: f64,
    pub efficiency: Metric,
}
impl Totals {
    pub fn bytes(&self) -> u64 {
        self.upload + self.download
    }
    pub fn occupancy(&self) -> Option<f64> {
        let valid = self.card_seconds + self.idle_seconds;
        (valid > 0).then_some(self.card_seconds as f64 / valid as f64)
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Row {
    pub name: String,
    pub model: String,
    pub totals: Totals,
    pub days: BTreeMap<String, Totals>,
    pub devices: Vec<Row>,
    pub removed: bool,
    pub me: bool,
    pub rank: Option<usize>,
    pub previous_rank: Option<usize>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Options {
    pub max_devices: usize,
    pub servers: Vec<String>,
    pub groups: Vec<String>,
    pub users: Vec<String>,
    pub models: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Hour {
    pub server: String,
    pub start: i64,
    pub cpu: Metric,
}

impl Hour {
    pub fn label(&self) -> String {
        format!(
            "{}  {:02}:00",
            super::date(self.start),
            super::period::hour(self.start).1
        )
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub hourly: Vec<Hour>,
    pub view: View,
    pub range: Range,
    pub totals: Totals,
    pub previous: Option<Totals>,
    pub year_ago: Option<Totals>,
    pub days: BTreeMap<String, Totals>,
    pub servers: Vec<Row>,
    pub models: Vec<Row>,
    pub users: Vec<Row>,
    /// Fraction of observed server time with enough idle devices. Monday first.
    pub availability: Vec<Option<f64>>,
    #[serde(skip)]
    pub options: Options,
    pub path: PathBuf,
    pub size: u64,
    pub since: Option<String>,
    pub lifetime_bytes: u64,
    pub legacy_bytes: u64,
}

fn quoted(value: &str) -> String {
    let prefix = if value.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        "'"
    } else {
        ""
    };
    format!("\"{prefix}{}\"", value.replace('"', "\"\""))
}

impl Report {
    pub fn csv(&self) -> String {
        use std::fmt::Write;
        let mut csv = String::from(
            "scope,name,device,date,seconds,card_seconds,shared_seconds,exclusive_seconds,active_days,peak,observed_seconds,coverage,idle_seconds,unknown_seconds,upload,download,interruptions,energy_kwh",
        );
        let metrics = [
            "cpu",
            "utilization",
            "memory_mib",
            "temperature_c",
            "power_w",
            "efficiency",
        ];
        for name in metrics {
            let _ = write!(csv, ",{name}_mean,{name}_peak,{name}_seconds");
        }
        csv.push_str(",history_truncated\r\n");
        let mut line = |kind: &str, name: &str, device: &str, day: &str, t: &Totals| {
            let _ = write!(
                csv,
                "{kind},{},{},{day},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
                quoted(name),
                quoted(device),
                t.seconds,
                t.card_seconds,
                t.shared_seconds,
                t.exclusive_seconds,
                t.active_days,
                t.peak,
                t.observed_seconds,
                t.coverage,
                t.idle_seconds,
                t.unknown_seconds,
                t.upload,
                t.download,
                t.interruptions,
                t.energy_kwh
            );
            for m in [
                &t.cpu,
                &t.utilization,
                &t.memory_mib,
                &t.temperature_c,
                &t.power_w,
                &t.efficiency,
            ] {
                if m.seconds == 0 {
                    csv.push_str(",,,0")
                } else {
                    let _ = write!(csv, ",{},{},{}", m.mean, m.peak, m.seconds);
                }
            }
            let _ = write!(csv, ",{}\r\n", t.history_truncated);
        };
        line("total", "", "", "", &self.totals);
        if let Some(t) = &self.previous {
            line("previous", "", "", "", t)
        }
        if let Some(t) = &self.year_ago {
            line("year_ago", "", "", "", t)
        }
        for (day, t) in &self.days {
            line("day", "", "", day, t)
        }
        for (kind, rows) in [
            ("server", &self.servers),
            ("model", &self.models),
            ("user", &self.users),
        ] {
            for r in rows {
                line(kind, &r.name, "", "", &r.totals);
                for (day, t) in &r.days {
                    line(kind, &r.name, "", day, t)
                }
                for d in &r.devices {
                    line("device", &r.name, &d.name, "", &d.totals);
                }
            }
        }
        for h in &self.hourly {
            line(
                "hour",
                &h.server,
                "",
                &h.start.to_string(),
                &Totals {
                    cpu: h.cpu.clone(),
                    ..Default::default()
                },
            );
        }
        csv
    }
}
