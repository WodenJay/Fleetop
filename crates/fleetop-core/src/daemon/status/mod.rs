mod devices;
mod inspect;
mod jobs;

use super::{Monitoring, Settings};
use crate::{
    filter::{Filter, Selection},
    model::{Diagnostic, Measurement, Memory, Snapshot},
    settings::{GroupScope, Organization},
    summary::Totals,
};
pub use devices::{Device, DeviceDetails, DeviceUser};
pub use inspect::Point as HistoryPoint;
pub use jobs::{IgnoreTarget, Job, JobDevice, Jobs, RuleStatus};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, time::Duration};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

#[derive(Clone, Serialize, Deserialize)]
pub struct StatusOptions {
    #[serde(default)]
    pub watch: bool,
    #[serde(default)]
    pub cpu: bool,
    #[serde(default)]
    pub cpu_search: Option<String>,
    pub scope: GroupScope,
    pub filter: Filter,
    pub device_rows: bool,
    pub free_only: bool,
    pub fresh: bool,
    pub timeout: Duration,
    pub jobs: Jobs,
    pub inspect: bool,
    pub history: bool,
}

impl Default for StatusOptions {
    fn default() -> Self {
        Self {
            watch: false,
            cpu: false,
            cpu_search: None,
            scope: GroupScope::default(),
            filter: Filter::default(),
            device_rows: false,
            free_only: false,
            fresh: false,
            timeout: Duration::from_secs(15),
            jobs: Jobs::None,
            inspect: false,
            history: false,
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct Status {
    #[serde(default)]
    monitoring: Monitoring,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    ignore_targets: Vec<IgnoreTarget>,
    pub servers: Vec<Server>,
    pub has_free_evidence: bool,
    pub removed: Vec<String>,
    pub inspection: Option<inspect::Inspection>,
    device_data: BTreeMap<String, devices::DeviceData>,
    pub summary: Totals,
    pub users: BTreeMap<String, crate::users::Usage>,
    pub groups: BTreeMap<String, Totals>,
}

#[derive(Serialize, Deserialize)]
pub struct Server {
    pub alias: String,
    pub state: State,
    pub last_sample_at: Option<String>,
    pub age_seconds: Option<f64>,
    pub stale: bool,
    pub cpu_percent: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu: Option<crate::model::Cpu>,
    pub memory: Memory,
    pub devices: Vec<Device>,
    pub error: Option<String>,
    pub retries_exhausted: bool,
    pub retry_in_seconds: Option<u64>,
    pub diagnostics: Vec<Diagnostic>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jobs: Option<Vec<Job>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<jobs::RuleRow>,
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

impl Server {
    pub fn process_visibility(&self) -> &'static str {
        if self.jobs.is_none() {
            "unavailable"
        } else if self
            .diagnostics
            .iter()
            .any(|d| d.code.is_failure() || d.code == crate::model::Cause::Incomplete)
        {
            "partial"
        } else {
            "complete"
        }
    }

    fn new(host: &Snapshot, now: OffsetDateTime, eligible: bool, timed_out: bool) -> Self {
        let mut row = Self {
            alias: host.alias.clone(),
            state: State::Connecting,
            last_sample_at: host.last_seen.and_then(|at| at.format(&Rfc3339).ok()),
            age_seconds: host.last_seen.map(|at| (now - at).as_seconds_f64()),
            stale: host.last_seen.is_some() && !host.live_at(now),
            cpu_percent: None,
            cpu: None,
            memory: Memory::default(),
            devices: vec![],
            diagnostics: vec![],
            jobs: None,
            rules: vec![],
            error: None,
            retries_exhausted: false,
            retry_in_seconds: None,
        };
        if let Some(failure) = &host.failure {
            row.state = State::Unreachable;
            row.retries_exhausted = failure.retry_at.is_none();
            row.retry_in_seconds = failure.retry_in_seconds();
            row.error = Some(match &row.last_sample_at {
                Some(at) => format!("{} Last sample stale ({at}).", failure.error),
                None => failure.error.clone(),
            });
        } else if eligible {
            row.state = State::Online;
            row.cpu_percent = host.cpu_percent;
            row.memory = host.ram.clone();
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

    fn populate(&mut self, host: &Snapshot, selection: &Selection, options: &StatusOptions) {
        self.jobs = options.jobs.collect(host, selection);
        self.diagnostics = host
            .diagnostics
            .iter()
            .filter(|d| selection.vendor(d.vendor))
            .filter(|d| match d.measurement {
                Measurement::Inventory | Measurement::Processes => true,
                Measurement::Utilization => options.jobs == Jobs::None && !options.free_only,
                Measurement::UsedMemory | Measurement::TotalMemory => {
                    options.jobs == Jobs::None
                        && (!options.free_only || options.filter.min_memory_mib.is_some())
                }
                _ => false,
            })
            .cloned()
            .collect();
        if options.cpu {
            let cpu = &host.cpu;
            self.cpu = Some(crate::model::Cpu {
                model: cpu.model.clone(),
                cores: host.cores,
                used_cores: cpu.used_cores,
                logical: cpu.logical.clone(),
                top: cpu.top.clone(),
                processes: if options.inspect {
                    cpu.processes.clone()
                } else {
                    None
                },
                trend: host.cpu_history.iter().map(|s| s.value).collect(),
            });
        }
    }
}

pub(super) fn eligible(
    h: &Snapshot,
    now: OffsetDateTime,
    requested: Option<OffsetDateTime>,
) -> bool {
    h.live_at(now) && requested.is_none_or(|at| h.last_seen > Some(at))
}

impl StatusOptions {
    pub(super) fn selects(&self, aliases: &[String], layout: &Organization, alias: &str) -> bool {
        (if aliases.is_empty() {
            !layout.hidden.contains(alias)
        } else {
            aliases.iter().any(|a| a == alias)
        }) && self.scope.matches(layout, alias)
    }
}

impl Status {
    pub fn monitoring(&self) -> Monitoring {
        self.monitoring
    }

    pub(super) fn collect<'a>(
        hosts: impl Iterator<Item = &'a Snapshot>,
        settings: &Settings,
        options: &StatusOptions,
        requested: Option<OffsetDateTime>,
        timed_out: bool,
        removed: Vec<String>,
    ) -> Self {
        let now = OffsetDateTime::now_utc();
        let mut effective;
        let options = if settings.monitoring() == Monitoring::Both {
            options
        } else {
            effective = options.clone();
            if !settings.monitoring().gpu() {
                effective.cpu_search = effective.cpu_search.or(effective.filter.search.take());
                effective.jobs = Jobs::None;
            } else {
                effective.cpu = false;
            }
            &effective
        };
        let mut summary = Totals::default();
        let mut groups = BTreeMap::<String, Totals>::new();
        let mut servers = Vec::new();
        let mut device_data = BTreeMap::new();
        let mut ignore_targets = Vec::new();
        let mut has_free_evidence = false;
        let mut inspection = None;
        let mut live = Vec::new();
        for host in hosts {
            let display_name = settings.organization.display_name(&host.alias);
            if options
                .cpu_search
                .as_ref()
                .is_some_and(|text| !host.matches_cpu(display_name, text))
            {
                continue;
            }
            let selection = options.filter.on(host, display_name);
            let eligible = eligible(host, now, requested);
            if eligible
                && !options.device_rows
                && options.jobs == Jobs::None
                && !selection.server()
                && !selection.evidence_failed()
            {
                continue;
            }
            let mut server = Server::new(host, now, eligible, timed_out);
            if eligible {
                live.push(host);
                if options.watch && matches!(options.jobs, Jobs::List { .. }) && !options.inspect {
                    ignore_targets.extend(
                        host.jobs(false)
                            .filter(|(p, _)| selection.process(p))
                            .filter_map(|(p, _)| IgnoreTarget::new(&host.alias, p)),
                    );
                }
                let devices = if options.free_only {
                    let availability = selection.availability();
                    has_free_evidence |= availability.has_evidence;
                    availability.devices
                } else {
                    host.gpus
                        .iter()
                        .filter(|gpu| !options.device_rows || selection.device(gpu))
                        .collect()
                };
                server.populate(host, &selection, options);
                let (rows, data) = devices::DeviceData::collect(host, devices, &selection);
                server.devices = rows;
                device_data.insert(host.alias.clone(), data);
            }
            if options.inspect && inspection.is_none() {
                inspection = Some(inspect::Inspection::new(
                    host,
                    eligible,
                    settings.organization.note(&host.alias),
                    options.history.then_some(now),
                ));
            }
            let group = settings.organization.original_group(&host.alias);
            let totals = groups.entry(group.to_owned()).or_default();
            if host.failure.is_some() || eligible {
                summary.observe_at(host, now);
                totals.observe_at(host, now);
            }
            if let Jobs::Rules { full_command } = options.jobs {
                server.add_rules(host, &selection, settings, eligible, full_command);
            }
            servers.push(server);
        }
        let users = crate::users::summarize(live.into_iter());
        Status {
            monitoring: settings.monitoring(),
            servers,
            has_free_evidence,
            removed,
            inspection,
            device_data,
            ignore_targets,
            summary,
            users,
            groups,
        }
    }
}
