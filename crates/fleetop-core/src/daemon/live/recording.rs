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
    previous: Option<(i64, String, stats::Observation)>,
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
    pub fn ready(&mut self, truncated: Option<stats::Range>) {
        if let Some(gap) = truncated {
            // A short gap must not join observations across a dropped sample.
            self.previous = None;
            let mut end = gap.end;
            for (since, policy) in self.policies.iter().rev() {
                let start = gap.start.max(*since);
                if start < end {
                    self.traffic
                        .truncated(&policy.group, stats::Range { start, end });
                    end = start;
                }
                if end == gap.start {
                    break;
                }
            }
        }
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
        let observed = stats::Observation::new(sample, &policy.ignored);
        self.previous = Some((at, policy.group.clone(), observed));
    }
}

#[test]
fn recording_applies_ignore_rules_without_claiming_unidentified_time_as_exclusive() {
    let home = crate::support::Home::new();
    let path = home.path().join("statistics.sqlite");
    let mut sample = crate::monitor::sample_frame(
        b"@fleetop:gpu
0,T4,0,10,20
@fleetop:gpu-status 0
@fleetop:process
gpu 0
job 0 1 5
job 0 2 3
job 0 3 2
ps 1 lee 0 1
ps 2 sam 0 1
args 2 10 747261696e657200
@fleetop:end\n",
    );
    let rule = IgnoreRule::from_process(&sample.processes.as_ref().unwrap()[1]).unwrap();
    let mut settings = Settings::default();
    settings.ignored.insert(sample.alias.clone(), vec![rule]);
    let mut recording = Recording::new(&sample.alias, &settings, &Traffic::test(&path));
    for at in [10, 20] {
        sample.last_seen = Some(time::OffsetDateTime::from_unix_timestamp(at).unwrap());
        recording.sample(&sample, false);
    }
    let report = stats::Store::open(&path)
        .unwrap()
        .report(
            &stats::Query {
                view: stats::View::Leaderboard,
                period: stats::Period::All,
                ..Default::default()
            },
            20,
            &[],
        )
        .unwrap();
    assert_eq!(report.users.len(), 1);
    assert_eq!(report.users[0].name, "lee");
    let totals = &report.users[0].totals;
    assert_eq!(totals.card_seconds, 10);
    assert_eq!(totals.exclusive_seconds, 0);
    assert_eq!(totals.coverage, 0.);
}
