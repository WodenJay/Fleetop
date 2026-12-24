use super::Info;
use crate::{
    model::{Diagnostic, Measurement, Memory, Occupancy, Snapshot, Vendor},
    monitor,
    settings::Organization,
    summary::{self, Totals},
};
use async_executor::LocalExecutor;
use serde::{Deserialize, Serialize};
use std::{
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct StatusOptions {
    pub fresh: bool,
    pub timeout: Duration,
    pub jobs: Jobs,
}

impl Default for StatusOptions {
    fn default() -> Self {
        Self {
            fresh: false,
            timeout: Duration::from_secs(15),
            jobs: Jobs::None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Jobs {
    None,
    Programs,
    FullCommand,
}

impl Jobs {
    fn collect(self, host: &Snapshot) -> Option<Vec<Job>> {
        if self == Self::None {
            return None;
        }
        // A failed vendor can hide another vendor's confirmed empty list.
        let Some(processes) = &host.processes else {
            let complete_scope = host.gpus.iter().any(|g| g.processes_complete);
            let no_devices = host.gpus.is_empty()
                && !host.inventory_failed()
                && !host
                    .diagnostics
                    .iter()
                    .any(|d| d.measurement == Measurement::Processes && d.code.is_failure());
            return (complete_scope || no_devices).then(Vec::new);
        };
        Some(
            processes
                .iter()
                .map(|p| Job {
                    pid: p.pid,
                    user: p.user.clone(),
                    cpu_percent: p.cpu_percent,
                    runtime_seconds: p.runtime_secs,
                    program: p.command.as_ref().and_then(|c| c.program.clone()),
                    command: p
                        .command_text()
                        .filter(|_| self == Self::FullCommand)
                        .map(str::to_owned),
                    memory_mib: p.memory_mib(),
                    devices: p
                        .devices
                        .iter()
                        .map(|d| JobDevice {
                            vendor: d.id.vendor,
                            id: d.index.clone(),
                            memory_mib: d.mib,
                        })
                        .collect(),
                })
                .collect(),
        )
    }
}

#[derive(Serialize, Deserialize)]
pub struct Job {
    pub pid: u32,
    pub user: Option<String>,
    pub cpu_percent: Option<f32>,
    pub runtime_seconds: Option<u64>,
    pub program: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    pub memory_mib: Option<u64>,
    pub devices: Vec<JobDevice>,
}

#[derive(Serialize, Deserialize)]
pub struct JobDevice {
    pub vendor: Vendor,
    pub id: String,
    pub memory_mib: Option<u64>,
}

#[derive(Serialize, Deserialize)]
pub struct Status {
    pub servers: Vec<Server>,
    pub summary: Totals,
    pub users: std::collections::BTreeMap<String, crate::users::Usage>,
}

#[derive(Serialize, Deserialize)]
pub struct Server {
    pub alias: String,
    pub state: State,
    pub last_sample_at: Option<String>,
    pub age_seconds: Option<f64>,
    pub stale: bool,
    pub cpu_percent: Option<u8>,
    pub memory: Memory,
    pub devices: Vec<Device>,
    pub error: Option<String>,
    pub retries_exhausted: bool,
    pub diagnostics: Vec<Diagnostic>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jobs: Option<Vec<Job>>,
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Connecting,
    NeverSampled,
    Online,
    Stale,
    Unreachable,
}

#[derive(Serialize, Deserialize)]
pub struct Device {
    pub vendor: Vendor,
    pub id: String,
    pub model: String,
    pub occupancy: Occupancy,
    pub utilization_percent: Option<u8>,
    pub memory: Memory,
    pub mine: bool,
}

impl Server {
    fn status(
        host: &Snapshot,
        now: OffsetDateTime,
        eligible: bool,
        timed_out: bool,
        jobs: Jobs,
    ) -> Self {
        let mut row = Self {
            alias: host.alias.clone(),
            state: State::Connecting,
            last_sample_at: host.last_seen.and_then(|at| at.format(&Rfc3339).ok()),
            age_seconds: host.last_seen.map(|at| (now - at).as_seconds_f64()),
            stale: host.last_seen.is_some() && !host.live_at(now),
            cpu_percent: None,
            memory: Memory::default(),
            devices: vec![],
            diagnostics: vec![],
            jobs: None,
            error: None,
            retries_exhausted: false,
        };
        if let Some(failure) = &host.failure {
            row.state = State::Unreachable;
            row.retries_exhausted = failure.retry_at.is_none();
            row.error = Some(match &row.last_sample_at {
                Some(at) => format!("{} Last sample stale ({at}).", failure.error),
                None => failure.error.clone(),
            });
        } else if eligible {
            row.state = State::Online;
            row.cpu_percent = host.cpu_percent;
            row.memory = host.ram.clone();
            row.jobs = jobs.collect(host);
            row.diagnostics = host
                .diagnostics
                .iter()
                .filter(|d| {
                    if jobs != Jobs::None {
                        return matches!(
                            d.measurement,
                            Measurement::Inventory | Measurement::Processes
                        );
                    }
                    matches!(
                        d.measurement,
                        Measurement::Inventory
                            | Measurement::Processes
                            | Measurement::Utilization
                            | Measurement::UsedMemory
                            | Measurement::TotalMemory
                    )
                })
                .cloned()
                .collect();
            row.devices = host
                .gpus
                .iter()
                .map(|gpu| Device {
                    vendor: gpu.id.vendor,
                    id: gpu.index.clone(),
                    model: gpu.model.clone(),
                    occupancy: gpu.occupancy(),
                    utilization_percent: gpu.utilization,
                    memory: gpu.memory.clone(),
                    mine: gpu.used_by(&host.ssh_user),
                })
                .collect();
        } else {
            row.error = Some(match &row.last_sample_at {
                Some(at) if row.stale => {
                    row.state = State::Stale;
                    if timed_out {
                        format!("Timed out waiting for a new sample. Last sample stale ({at}).")
                    } else {
                        format!("Last sample stale ({at}).")
                    }
                }
                Some(_) => {
                    row.state = State::Online;
                    "Timed out waiting for a fresh sample.".into()
                }
                None if timed_out => {
                    row.state = State::NeverSampled;
                    "Timed out waiting for the first sample.".into()
                }
                None => "Connecting; no sample received yet.".into(),
            });
        }
        row
    }
}

struct Readings {
    hosts: Vec<Snapshot>,
    revision: u64,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct Settings {
    #[serde(flatten)]
    organization: Organization,
    ignored: std::collections::HashMap<String, Vec<crate::model::IgnoreRule>>,
}

pub(super) struct Live {
    started: Instant,
    aliases: Vec<String>,
    settings: Settings,
    readings: Mutex<Readings>,
    changed: Condvar,
}

impl Live {
    pub fn start(
        executor: &LocalExecutor<'_>,
        aliases: Vec<String>,
        settings: Settings,
    ) -> Arc<Self> {
        let hosts: Vec<_> = aliases
            .iter()
            .filter(|alias| !settings.organization.hidden.contains(*alias))
            .cloned()
            .map(|alias| Snapshot {
                alias,
                ..Default::default()
            })
            .collect();
        let live = Arc::new(Self {
            started: Instant::now(),
            aliases,
            settings,
            readings: Mutex::new(Readings { hosts, revision: 0 }),
            changed: Condvar::new(),
        });
        for (index, host) in live.readings.lock().unwrap().hosts.iter().enumerate() {
            executor
                .spawn(live.clone().collect(index, host.alias.clone()))
                .detach();
        }
        live
    }

    async fn collect(self: Arc<Self>, index: usize, alias: String) {
        loop {
            let (send, recv) = async_channel::bounded(1);
            let (result, _) = futures_lite::future::zip(monitor::run(alias.clone(), send), async {
                while let Ok(mut sample) = recv.recv().await {
                    if let Some(rules) = self.settings.ignored.get(&alias) {
                        sample.apply_rules(rules);
                    }
                    self.update(index, |host| host.observe(sample));
                }
            })
            .await;
            let Err(error) = result else {
                return;
            };
            let Some(retry) = self.update(index, |host| {
                host.fail(monitor::failure_message(&error).into())
            }) else {
                return;
            };
            // Isolated IPC tests can exercise the retry budget without a minute-long wait.
            let retry = super::home()
                .and_then(|_| std::env::var("FLEETOP_TEST_RETRY_MS").ok())
                .and_then(|ms| ms.parse::<u32>().ok())
                .map_or(retry, |ms| {
                    Instant::now() + Duration::from_millis(ms.into())
                });
            async_io::Timer::at(retry).await;
        }
    }

    fn update<T>(&self, index: usize, change: impl FnOnce(&mut Snapshot) -> T) -> T {
        let mut readings = self.readings.lock().unwrap();
        let result = change(&mut readings.hosts[index]);
        readings.revision += 1;
        self.changed.notify_all();
        result
    }

    pub fn inventory(&self) -> (&[String], &Organization) {
        (&self.aliases, &self.settings.organization)
    }

    pub fn info(&self, clients: usize) -> Info {
        let readings = self.readings.lock().unwrap();
        let hosts = &readings.hosts;
        Info {
            running: true,
            pid: std::process::id(),
            version: crate::VERSION.into(),
            uptime_seconds: self.started.elapsed().as_secs(),
            clients,
            monitored: hosts.len(),
            connected: hosts
                .iter()
                .filter(|h| h.last_seen.is_some() && h.failure.is_none())
                .count(),
            reconnecting: hosts
                .iter()
                .filter(|h| h.failure.as_ref().is_some_and(|f| f.retry_at.is_some()))
                .count(),
        }
    }

    pub fn status(
        &self,
        aliases: &[String],
        after: Option<u64>,
        requested: Option<OffsetDateTime>,
        options: StatusOptions,
    ) -> (u64, Status) {
        let (readings, wait) = self
            .changed
            .wait_timeout_while(self.readings.lock().unwrap(), options.timeout, |r| {
                if let Some(after) = after {
                    return r.revision == after;
                }
                let now = OffsetDateTime::now_utc();
                r.selected(aliases)
                    .any(|h| h.failure.is_none() && !eligible(h, now, requested))
            })
            .unwrap();
        readings.status(aliases, requested, wait.timed_out(), options.jobs)
    }

    pub fn refresh(
        &self,
        aliases: &[String],
        requested: Option<OffsetDateTime>,
        jobs: Jobs,
    ) -> (u64, Status) {
        self.readings
            .lock()
            .unwrap()
            .status(aliases, requested, false, jobs)
    }
}

fn eligible(h: &Snapshot, now: OffsetDateTime, requested: Option<OffsetDateTime>) -> bool {
    h.live_at(now) && requested.is_none_or(|at| h.last_seen > Some(at))
}

impl Readings {
    fn selected(&self, aliases: &[String]) -> impl Iterator<Item = &Snapshot> + Clone {
        self.hosts
            .iter()
            .filter(move |h| aliases.is_empty() || aliases.contains(&h.alias))
    }

    fn status(
        &self,
        aliases: &[String],
        requested: Option<OffsetDateTime>,
        timed_out: bool,
        jobs: Jobs,
    ) -> (u64, Status) {
        let hosts = self.selected(aliases);
        let now = OffsetDateTime::now_utc();
        let current = |h: &Snapshot| eligible(h, now, requested);
        let summary = summary::totals_at(
            hosts.clone().filter(|h| h.failure.is_some() || current(h)),
            now,
        );
        let users = crate::users::summarize(hosts.clone().filter(|h| current(h)));
        let servers = hosts
            .map(|h| Server::status(h, now, current(h), timed_out, jobs))
            .collect();
        (
            self.revision,
            Status {
                servers,
                summary,
                users,
            },
        )
    }
}
