use super::{Process, Snapshot};
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IgnoreRule {
    #[serde(default)]
    pub id: String,
    pub user: String,
    pub program: String,
    command_hash: [u8; 32],
}

impl IgnoreRule {
    pub fn from_process(job: &Process) -> Option<Self> {
        let command = job.command.as_ref()?;
        Some(Self {
            id: format!(
                "{:010x}",
                u64::from_be_bytes(
                    ring::rand::generate(&ring::rand::SystemRandom::new())
                        .ok()?
                        .expose()
                ) >> 24
            ),
            user: job.user.clone()?,
            program: command.program.clone()?,
            command_hash: command.hash,
        })
    }

    pub fn matches(&self, job: &Process) -> bool {
        job.user.is_some() && job.command.is_some() && self.could_match(job)
    }

    fn could_match(&self, job: &Process) -> bool {
        job.user.as_ref().is_none_or(|user| user == &self.user)
            && job
                .command
                .as_ref()
                .is_none_or(|c| c.hash == self.command_hash)
    }
}

impl Snapshot {
    pub fn jobs(&self, all: bool) -> impl Iterator<Item = (&Process, bool)> {
        let ignored = if all {
            self.ignored_processes.as_slice()
        } else {
            &[]
        };
        self.processes
            .iter()
            .flatten()
            .map(|p| (p, false))
            .chain(ignored.iter().map(|p| (p, true)))
    }

    pub fn apply_rules(&mut self, rules: &[IgnoreRule]) {
        if rules.is_empty() && self.ignored_processes.is_empty() {
            return;
        }
        let Some(jobs) = &mut self.processes else {
            return;
        };
        let had_ignored = !self.ignored_processes.is_empty();
        jobs.append(&mut self.ignored_processes);
        self.ignored_processes
            .extend(jobs.extract_if(.., |job| rules.iter().any(|rule| rule.matches(job))));
        if had_ignored || !self.ignored_processes.is_empty() {
            self.refresh_allocations();
            self.rank_cpu_users();
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Status<'a> {
    Running(&'a str),
    NotRunning,
    Unknown,
}

pub fn status<'a>(host: &'a Snapshot, rule: &IgnoreRule) -> Status<'a> {
    let Some(jobs) = host.processes.as_ref().filter(|_| host.live()) else {
        return Status::Unknown;
    };
    if let Some(command) = host
        .ignored_processes
        .iter()
        .find(|job| rule.matches(job))
        .and_then(|job| job.command_text())
    {
        return Status::Running(command);
    }
    if host.inventory_failed()
        || host.gpus.iter().any(|g| !g.processes_complete)
        || jobs.iter().any(|job| rule.could_match(job))
    {
        return Status::Unknown;
    }
    Status::NotRunning
}
