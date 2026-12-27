use super::{Settings, Snapshot, transport::Traffic};
use crate::{model::IgnoreRule, monitor::history::History, stats};

#[derive(PartialEq)]
struct Policy {
    group: String,
    ignored: Vec<IgnoreRule>,
}

impl Policy {
    fn new(alias: &str, settings: &Settings) -> Self {
        Self {
            group: settings.organization.original_group(alias).into(),
            ignored: settings.ignored.get(alias).cloned().unwrap_or_default(),
        }
    }
}

pub(super) struct Recording {
    traffic: Traffic,
    policies: Vec<(i64, Policy)>,
    previous: Option<(i64, String, Snapshot)>,
    deferred: Option<Snapshot>,
}

impl Recording {
    pub fn new(alias: &str, settings: &Settings, traffic: &Traffic) -> Self {
        Self {
            traffic: traffic.server(alias),
            policies: vec![(i64::MIN, Policy::new(alias, settings))],
            previous: None,
            deferred: None,
        }
    }
    pub fn configure(&mut self, alias: &str, settings: &Settings) {
        let next = Policy::new(alias, settings);
        if self.policies.last().is_none_or(|(_, old)| old != &next) {
            self.policies.push((stats::now(), next))
        }
    }
    pub fn sample(&mut self, sample: &Snapshot, deferred: bool) {
        if deferred {
            self.deferred = Some(sample.clone());
        } else {
            let mut batch = stats::Batch::default();
            self.observe(sample, &mut batch);
            self.traffic.record(&batch);
        }
    }
    pub fn history(&mut self, batch: &mut History) {
        let mut group = self.traffic.batch();
        batch.visit(|sample| self.observe(sample, &mut group));
        self.traffic.record(&group);
    }
    pub fn ready(&mut self) {
        if let Some(latest) = self.deferred.take() {
            self.sample(&latest, false)
        }
    }
    fn observe(&mut self, sample: &Snapshot, batch: &mut stats::Batch) {
        let Some(at) = sample.last_seen.map(|at| at.unix_timestamp()) else {
            return;
        };
        if let Some((start, group, prior)) = &self.previous {
            if *start >= at {
                return;
            }
            // Only consecutive observations bound an interval. A stall, sleep or
            // dropped archive must not extend the last known allocation through a gap.
            if at - start <= 15 {
                batch.push(prior, group, *start, at)
            }
        }
        let index = self
            .policies
            .partition_point(|(since, _)| *since <= at)
            .saturating_sub(1);
        self.policies.drain(..index);
        let policy = &self.policies[0].1;
        let mut observed = Snapshot {
            alias: sample.alias.clone(),
            ssh_user: sample.ssh_user.clone(),
            gpus: sample.gpus.clone(),
            vendor_errors: sample.vendor_errors.clone(),
            diagnostics: sample.diagnostics.clone(),
            cpu_percent: sample.cpu_percent,
            ..Default::default()
        };
        if !policy.ignored.is_empty() {
            observed.processes = sample.processes.clone();
            observed.apply_rules(&policy.ignored);
            observed.processes = None;
            observed.ignored_processes.clear();
        }
        // Even with a complete device list, an unidentified job prevents
        // proving that the one known login had this card to themselves.
        for gpu in &mut observed.gpus {
            if stats::anonymous(sample, &gpu.id) {
                gpu.processes_complete = false;
            }
        }
        self.previous = Some((at, policy.group.clone(), observed));
    }
}
