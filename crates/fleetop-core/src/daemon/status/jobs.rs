use super::{Server, Settings, Status};
use crate::{
    filter::Selection,
    model::{Snapshot, Vendor},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Jobs {
    None,
    List { all: bool, full_command: bool },
    Rules { full_command: bool },
}

impl Jobs {
    pub(super) fn collect(self, host: &Snapshot, selection: &Selection) -> Option<Vec<Job>> {
        if self == Self::None {
            return None;
        }
        // A failed vendor can hide another vendor's confirmed empty list.
        let mut scope = host.gpus.iter().filter(|g| selection.vendor(g.id.vendor));
        if !scope.clone().any(|g| g.processes_complete || g.has_jobs)
            && (selection.evidence_failed() || scope.next().is_some())
        {
            return None;
        }
        let Self::List { all, full_command } = self else {
            return Some(Vec::new());
        };
        Some(
            host.jobs(all)
                .filter(|(p, _)| selection.process(p))
                .map(|(p, ignored)| Job {
                    ignored: all.then_some(ignored),
                    pid: p.pid,
                    user: p.user.clone(),
                    cpu_percent: p.cpu_percent,
                    runtime_seconds: p.runtime_secs,
                    program: p.command.as_ref().and_then(|c| c.program.clone()),
                    command: p.command_text().filter(|_| full_command).map(str::to_owned),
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

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleStatus {
    Running,
    NotRunning,
    Unknown,
}

#[derive(Serialize, Deserialize)]
pub struct RuleRow {
    pub alias: String,
    pub id: String,
    pub user: String,
    pub program: String,
    pub status: RuleStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub struct Job {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ignored: Option<bool>,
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

// Keep confirmation identity on the private status channel, out of job reports.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct IgnoreTarget {
    pub(in crate::daemon) alias: String,
    pub(in crate::daemon) pid: u32,
    start: Option<u64>,
    user: String,
    command: [u8; 32],
}

impl IgnoreTarget {
    pub(in crate::daemon) fn new(alias: &str, job: &crate::model::Process) -> Option<Self> {
        Some(Self {
            alias: alias.into(),
            pid: job.pid,
            start: job.start_ticks,
            user: job.user.clone()?,
            command: job.command.as_ref()?.hash,
        })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }
}

impl Status {
    pub fn ignore_target(&self, alias: &str, pid: u32) -> Option<IgnoreTarget> {
        self.ignore_targets
            .iter()
            .find(|t| t.alias == alias && t.pid == pid)
            .cloned()
    }
}

impl Server {
    pub(super) fn add_rules(
        &mut self,
        host: &Snapshot,
        selection: &Selection,
        settings: &Settings,
        eligible: bool,
        full_command: bool,
    ) {
        use crate::model::ignored::{Status, status};
        for rule in settings.ignored.get(&host.alias).into_iter().flatten() {
            if !selection.rule(rule, eligible) {
                continue;
            }
            let observed = if eligible {
                status(host, rule)
            } else {
                Status::Unknown
            };
            let (state, command) = match observed {
                Status::Running(text) => {
                    (RuleStatus::Running, full_command.then(|| text.to_owned()))
                }
                Status::NotRunning => (RuleStatus::NotRunning, None),
                Status::Unknown => (RuleStatus::Unknown, None),
            };
            self.rules.push(RuleRow {
                alias: host.alias.clone(),
                id: rule.id.clone(),
                user: rule.user.clone(),
                program: rule.program.clone(),
                status: state,
                command,
            });
        }
    }
}
