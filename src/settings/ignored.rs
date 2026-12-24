use super::Layout;
use crate::model::Process;
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IgnoreRule {
    pub user: String,
    pub program: String,
    command_hash: [u8; 32],
}

impl IgnoreRule {
    pub fn from_process(job: &Process) -> Option<Self> {
        let command = job.command.as_ref()?;
        Some(Self {
            user: job.user.clone()?,
            program: command.program.clone()?,
            command_hash: command.hash,
        })
    }

    pub fn matches(&self, job: &Process) -> bool {
        job.user.is_some() && job.command.is_some() && self.could_match(job)
    }

    pub fn could_match(&self, job: &Process) -> bool {
        job.user.as_ref().is_none_or(|user| user == &self.user)
            && job
                .command
                .as_ref()
                .is_none_or(|c| c.hash == self.command_hash)
    }
}

impl Layout {
    pub fn ignored(&self, alias: &str) -> &[IgnoreRule] {
        self.ignored.get(alias).map_or(&[], Vec::as_slice)
    }

    pub fn set_ignored(&mut self, alias: &str, rule: &IgnoreRule, ignored: bool) {
        let rules = self.ignored.entry(alias.into()).or_default();
        if ignored {
            if !rules.contains(rule) {
                rules.push(rule.clone());
            }
        } else {
            rules.retain(|r| r != rule);
            if rules.is_empty() {
                self.ignored.remove(alias);
            }
        }
    }
}
