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
    pub cpu_percent: Option<u8>,
    pub memory: Memory,
    pub devices: Vec<Device>,
    pub error: Option<String>,
    pub retries_exhausted: bool,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Connecting,
    Online,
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

impl From<&Snapshot> for Server {
    fn from(host: &Snapshot) -> Self {
        let mut row = Self {
            alias: host.alias.clone(),
            state: State::Connecting,
            cpu_percent: None,
            memory: Memory::default(),
            devices: vec![],
            diagnostics: vec![],
            error: None,
            retries_exhausted: false,
        };
        if let Some(failure) = &host.failure {
            row.state = State::Unreachable;
            row.error = Some(failure.error.clone());
            row.retries_exhausted = failure.retry_at.is_none();
        } else if host.live() {
            row.state = State::Online;
            row.cpu_percent = host.cpu_percent;
            row.memory = host.ram.clone();
            row.diagnostics = host
                .diagnostics
                .iter()
                .filter(|d| {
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
            row.error = Some("Timed out waiting for the first sample.".into());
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
            connected: hosts.iter().filter(|h| h.live()).count(),
            reconnecting: hosts
                .iter()
                .filter(|h| h.failure.as_ref().is_some_and(|f| f.retry_at.is_some()))
                .count(),
        }
    }

    pub fn status(&self, aliases: &[String], after: Option<u64>) -> (u64, Status) {
        let selected = |h: &&Snapshot| aliases.is_empty() || aliases.contains(&h.alias);
        let (readings, _) = self
            .changed
            .wait_timeout_while(
                self.readings.lock().unwrap(),
                Duration::from_secs(15),
                |r| {
                    if let Some(after) = after {
                        return r.revision == after;
                    }
                    r.hosts
                        .iter()
                        .filter(selected)
                        .any(|h| !h.live() && h.failure.is_none())
                },
            )
            .unwrap();
        readings.status(aliases)
    }

    pub fn refresh(&self, aliases: &[String]) -> (u64, Status) {
        self.readings.lock().unwrap().status(aliases)
    }
}

impl Readings {
    fn status(&self, aliases: &[String]) -> (u64, Status) {
        let hosts = self
            .hosts
            .iter()
            .filter(|h| aliases.is_empty() || aliases.contains(&h.alias));
        let summary = summary::totals(hosts.clone());
        let users = crate::users::summarize(hosts.clone());
        let servers = hosts.map(Server::from).collect();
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
