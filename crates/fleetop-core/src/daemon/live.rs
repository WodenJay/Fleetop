use super::{Alert, AlertTarget, Info, alerts};
use crate::{
    filter::{Filter, Selection},
    inventory::{self, Sources},
    model::{Diagnostic, Measurement, Memory, Occupancy, Snapshot, Vendor},
    monitor,
    settings::{GroupScope, Organization, SettingsFile},
    summary::Totals,
    transport,
};
use async_executor::LocalExecutor;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    io,
    sync::{Arc, Condvar, Mutex, mpsc},
    time::{Duration, Instant},
};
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

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Jobs {
    None,
    List { all: bool, full_command: bool },
    Rules { full_command: bool },
}

impl Jobs {
    fn collect(self, host: &Snapshot, selection: &Selection) -> Option<Vec<Job>> {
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
    pub(super) alias: String,
    pub(super) pid: u32,
    start: Option<u64>,
    user: String,
    command: [u8; 32],
}

impl IgnoreTarget {
    fn new(alias: &str, job: &crate::model::Process) -> Option<Self> {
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

#[derive(Serialize, Deserialize)]
pub struct Status {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    ignore_targets: Vec<IgnoreTarget>,
    pub servers: Vec<Server>,
    pub has_free_evidence: bool,
    pub removed: Vec<String>,
    pub inspection: Option<super::inspect::Inspection>,
    pub(super) device_data: std::collections::BTreeMap<String, super::devices::DeviceData>,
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
    pub rules: Vec<RuleRow>,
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

    fn status(
        host: &Snapshot,
        now: OffsetDateTime,
        eligible: bool,
        timed_out: bool,
        jobs: Jobs,
        selection: &Selection,
        devices: &[&crate::model::Gpu],
    ) -> Self {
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
            row.jobs = jobs.collect(host, selection);
            row.diagnostics = host
                .diagnostics
                .iter()
                .filter(|d| selection.vendor(d.vendor))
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
            row.devices = devices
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

#[derive(Serialize, Deserialize)]
pub struct Dashboard {
    pub alerts: Vec<Alert>,
    pub run_id: u64,
    pub hosts: Vec<Snapshot>,
    pub aliases: Vec<String>,
    pub settings: Settings,
    pub settings_revision: u64,
}

type Fields = serde_json::Map<String, serde_json::Value>;

#[derive(Clone, Serialize)]
pub(super) struct Document {
    pub alerts: Vec<Alert>,
    #[serde(flatten)]
    pub settings: Settings,
    #[serde(flatten)]
    pub preferences: Fields,
}

impl Document {
    pub(super) fn remove_alert(&mut self, id: &str) -> io::Result<()> {
        let index = self
            .alerts
            .iter()
            .position(|alert| alert.id == id)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Unknown alert ID."))?;
        self.alerts.remove(index);
        Ok(())
    }

    pub(super) fn reconcile_alerts(&mut self, previous: Option<&Organization>) {
        let organization = &self.settings.organization;
        let previous = previous.unwrap_or(organization);
        self.alerts.retain_mut(|alert| {
            if alert.triggered.is_some() {
                return true;
            }
            match &mut alert.targets {
                AlertTarget::Fixed(aliases) => {
                    aliases.retain(|alias| !organization.hidden.contains(alias));
                    !aliases.is_empty()
                }
                AlertTarget::Group(name) => {
                    let Some(current) = organization.current_group(previous, name) else {
                        return false;
                    };
                    *name = current.to_owned();
                    true
                }
                AlertTarget::AllVisible => true,
            }
        });
    }

    pub(super) fn merge_preferences(&mut self, preferences: Fields) -> io::Result<()> {
        let shared = serde_json::to_value(&self.settings)?;
        self.preferences.extend(
            preferences
                .into_iter()
                .filter(|(key, _)| key != "alerts" && shared.get(key).is_none()),
        );
        Ok(())
    }

    pub fn open(mut preferences: Fields) -> io::Result<Self> {
        let alerts = preferences
            .remove("alerts")
            .map(serde_json::from_value)
            .transpose()?
            .unwrap_or_default();
        let mut settings: Settings =
            serde_json::from_value(serde_json::Value::Object(preferences.clone()))?;
        // Legacy rules had no public ID. Preserve their initial number on the next save.
        for rules in settings.ignored.values_mut() {
            for (index, rule) in rules.iter_mut().enumerate() {
                if rule.id.is_empty() {
                    rule.id = format!("legacy-{}", index + 1);
                }
            }
        }
        let shared = serde_json::to_value(&settings)?;
        preferences.retain(|key, _| shared.get(key).is_none());
        Ok(Self {
            alerts,
            settings,
            preferences,
        })
    }
}

#[derive(Serialize, Deserialize)]
pub(super) enum Change {
    Commit {
        revision: u64,
        settings: Box<Settings>,
        preferences: Fields,
    },
    Ignore {
        alias: String,
        pid: u32,
        #[serde(default)]
        expected: Option<IgnoreTarget>,
    },
    Preferences(Fields),
    #[serde(skip)]
    Discover,
    #[serde(skip)]
    Lease {
        client: std::thread::ThreadId,
        aliases: Vec<String>,
    },
}

#[derive(Serialize, Deserialize)]
pub struct Reconnect {
    pub alias: String,
    pub outcome: Outcome,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    AlreadyOnline,
    Connecting,
    Retrying,
    Recovered,
    Failed,
}

struct Retry {
    wake: async_channel::Receiver<()>,
    signal: async_channel::Sender<()>,
    at: Option<Instant>,
    reply: Option<mpsc::Sender<Result<(), String>>>,
}

impl Retry {
    fn new(at: Option<Instant>) -> Self {
        let (signal, wake) = async_channel::bounded(1);
        Self {
            wake,
            signal,
            at,
            reply: None,
        }
    }
}

type Pending = (Change, async_channel::Sender<Result<u64, String>>);

type Resolution = (String, io::Result<transport::Resolved>);

struct DestinationCheck {
    placeholder: Snapshot,
    resume: async_channel::Receiver<()>,
    // Dropping a check releases its collector, unless the task was replaced.
    _guard: async_channel::Sender<()>,
}

impl DestinationCheck {
    fn new(alias: String) -> Self {
        let (guard, resume) = async_channel::bounded(1);
        Self {
            placeholder: Snapshot {
                alias,
                ..Default::default()
            },
            resume,
            _guard: guard,
        }
    }
}

struct Readings {
    checking: HashMap<String, DestinationCheck>,
    updates: Arc<super::update::Updates>,
    document: Document,
    file: SettingsFile,
    confirmations: HashMap<(String, String), crate::model::Confirmation>,
    sources: Sources,
    destinations: HashMap<String, [u8; 32]>,
    settings_revision: u64,
    leases: HashMap<std::thread::ThreadId, Vec<String>>,
    hosts: Vec<Snapshot>,
    retries: HashMap<String, Retry>,
    parked: HashMap<String, crate::model::Failure>,
    revision: u64,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Settings {
    #[serde(flatten)]
    pub organization: Organization,
    pub ignored: std::collections::HashMap<String, Vec<crate::model::IgnoreRule>>,
}

impl Settings {
    pub(super) fn unignore(&mut self, alias: &str, id: &str) -> io::Result<()> {
        let rules = self
            .ignored
            .get_mut(alias)
            .ok_or_else(|| io::Error::other("Unknown rule ID."))?;
        let index = rules
            .iter()
            .position(|rule| rule.id == id)
            .ok_or_else(|| io::Error::other("Unknown rule ID."))?;
        rules.remove(index);
        if rules.is_empty() {
            self.ignored.remove(alias);
        }
        Ok(())
    }
}

pub(super) struct Live {
    run_id: u64,
    started: Instant,
    readings: Mutex<Readings>,
    changed: Condvar,
}

impl Live {
    pub fn start(sources: Sources, file: SettingsFile, document: Document) -> Arc<Self> {
        let run_id = OffsetDateTime::now_utc().unix_timestamp_nanos() as u64;
        let mut readings = Readings {
            checking: HashMap::new(),
            updates: super::update::Updates::start(&document.preferences),
            document,
            file,
            confirmations: HashMap::new(),
            sources,
            destinations: HashMap::new(),
            // A write queued before replacement must not match the new run.
            settings_revision: run_id,
            leases: HashMap::new(),
            retries: HashMap::new(),
            parked: HashMap::new(),
            hosts: Vec::new(),
            revision: 0,
        };
        readings.reconcile();
        readings.document.reconcile_alerts(None);
        Arc::new(Self {
            run_id,
            started: Instant::now(),
            readings: Mutex::new(readings),
            changed: Condvar::new(),
        })
    }

    pub fn updates(&self) -> Arc<super::update::Updates> {
        self.readings.lock().unwrap().updates.clone()
    }

    pub async fn manage(
        self: Arc<Self>,
        executor: &LocalExecutor<'_>,
        pending: async_channel::Receiver<Pending>,
    ) {
        use futures_lite::future::or;
        enum Event {
            Scan,
            Resolved(Resolution),
            Request(Result<Pending, async_channel::RecvError>),
        }
        let mut tasks = HashMap::new();
        let mut checks = HashMap::new();
        let mut results = async_channel::unbounded::<Resolution>();
        let mut resolved = HashMap::new();
        let mut tick = async_io::Timer::interval(Duration::from_secs(1));
        loop {
            {
                let readings = self.readings.lock().unwrap();
                let active = |alias: &String| readings.hosts.iter().any(|h| &h.alias == alias);
                tasks.retain(|alias, _| !resolved.contains_key(alias) && active(alias));
                checks.retain(|alias, _| readings.checking.contains_key(alias) && active(alias));
                for host in &readings.hosts {
                    if readings.checking.contains_key(&host.alias) {
                        // Existing collectors hold samples. A returning alias must validate
                        // its parked failure before the collector can wait on its retry.
                        checks.entry(host.alias.clone()).or_insert_with(|| {
                            let alias = host.alias.clone();
                            let sender = results.0.clone();
                            executor.spawn(async move {
                                let result = transport::resolve(&alias).await;
                                let _ = sender.try_send((alias, result));
                            })
                        });
                        continue;
                    }
                    tasks.entry(host.alias.clone()).or_insert_with(|| {
                        executor.spawn(
                            self.clone()
                                .collect(host.alias.clone(), resolved.remove(&host.alias)),
                        )
                    });
                }
            }
            let event = or(
                async {
                    (&mut tick).await;
                    Event::Scan
                },
                or(
                    async { Event::Resolved(results.1.recv().await.unwrap()) },
                    async { Event::Request(pending.recv().await) },
                ),
            )
            .await;
            match event {
                Event::Resolved((alias, config)) => {
                    let mut r = self.readings.lock().unwrap();
                    if r.checking.remove(&alias).is_some() {
                        if r.resolve_destination(&alias, config.as_ref().ok()) {
                            resolved.insert(alias, config);
                        }
                        r.revision += 1;
                        self.changed.notify_all();
                    }
                }
                Event::Scan | Event::Request(Ok((Change::Discover, _))) => {
                    let sources = inventory::scan();
                    let mut r = self.readings.lock().unwrap();
                    if sources != r.sources {
                        // Discard results from superseded edits. A slow ssh -G
                        // must not hold up leases, queries or a healthy peer.
                        checks.clear();
                        results = async_channel::unbounded();
                        r.recheck_destinations();
                        if sources.aliases != r.sources.aliases {
                            r.settings_revision += 1;
                        }
                        r.sources = sources;
                        r.reconcile();
                        r.revision += 1;
                        self.changed.notify_all();
                    }
                    if let Event::Request(Ok((_, reply))) = event {
                        let _ = reply.try_send(Ok(r.settings_revision));
                    }
                }
                Event::Request(Err(_)) => return,
                Event::Request(Ok((change, reply))) => {
                    let result = self.change(change);
                    let _ = reply.try_send(result.map_err(|e| e.to_string()));
                }
            }
        }
    }

    fn change(&self, change: Change) -> io::Result<u64> {
        let mut r = self.readings.lock().unwrap();
        let commit = |r: &mut Readings, settings: Settings, preferences| -> io::Result<()> {
            let mut next = r.document.clone();
            next.settings = settings;
            next.reconcile_alerts(Some(&r.document.settings.organization));
            next.merge_preferences(preferences)?;
            r.save(next)?;
            for host in &mut r.hosts {
                host.apply_rules(
                    r.document
                        .settings
                        .ignored
                        .get(&host.alias)
                        .map_or(&[], Vec::as_slice),
                );
            }
            r.settings_revision += 1;
            r.reconcile();
            Ok(())
        };
        match change {
            Change::Discover => unreachable!(),
            Change::Ignore {
                alias,
                pid,
                expected,
            } => {
                let (job, ignored) = r
                    .hosts
                    .iter()
                    .find(|h| h.alias == alias)
                    .map(|h| r.checked_snapshot(h))
                    .filter(|h| h.live())
                    .and_then(|h| h.jobs(true).find(|(p, _)| p.pid == pid))
                    .ok_or_else(|| io::Error::other("PID not found in a live sample."))?;
                if expected.is_some() && expected != IgnoreTarget::new(&alias, job) {
                    return Err(io::Error::other("Process changed. Select it again."));
                }
                if ignored {
                    return Ok(r.settings_revision);
                }
                let rule = crate::model::IgnoreRule::from_process(job).ok_or_else(|| {
                    io::Error::other("Cannot establish the user and exact command for this PID.")
                })?;
                let mut settings = r.document.settings.clone();
                settings.ignored.entry(alias).or_default().push(rule);
                commit(&mut r, settings, Fields::new())?;
            }
            Change::Preferences(preferences) => {
                let mut next = r.document.clone();
                next.merge_preferences(preferences)?;
                r.save(next)?;
                return Ok(r.settings_revision);
            }
            Change::Commit {
                revision,
                settings,
                preferences,
            } => {
                if revision != r.settings_revision {
                    return Err(io::Error::other("Settings changed. Try your edit again."));
                }
                commit(&mut r, *settings, preferences)?;
            }
            Change::Lease { client, aliases } => {
                if aliases.is_empty() {
                    r.leases.remove(&client);
                } else {
                    r.leases.insert(client, aliases);
                }
                r.reconcile();
                return Ok(r.settings_revision);
            }
        }
        r.revision += 1;
        self.changed.notify_all();
        Ok(r.settings_revision)
    }

    pub fn alerts(&self) -> Vec<Alert> {
        self.readings.lock().unwrap().document.alerts.clone()
    }

    pub fn edit_alert(&self, edit: super::AlertEdit) -> io::Result<Option<Alert>> {
        let mut r = self.readings.lock().unwrap();
        let mut next = r.document.clone();
        let mut added = None;
        match edit {
            super::AlertEdit::Remove(id) => next.remove_alert(&id)?,
            super::AlertEdit::Set {
                mut targets,
                armed,
                condition,
            } => {
                let organization = &next.settings.organization;
                match &mut targets {
                    AlertTarget::Fixed(aliases) => {
                        aliases.sort_unstable();
                        aliases.dedup();
                        if aliases.is_empty()
                            || aliases.iter().any(|alias| {
                                !r.sources.aliases.contains(alias)
                                    || organization.hidden.contains(alias)
                            })
                        {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidInput,
                                "Choose a visible host. Unhide hidden hosts first.",
                            ));
                        }
                    }
                    AlertTarget::Group(name)
                        if !organization.groups().any(|group| group == name) =>
                    {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            format!("Unknown group: {name}"),
                        ));
                    }
                    _ => (),
                }
                let matches = |alert: &Alert| {
                    alert.triggered.is_none()
                        && alert.targets == targets
                        && alert.condition == condition
                };
                let current = next.alerts.iter().find(|alert| matches(alert));
                if current.is_some() == armed {
                    return Ok(current.cloned());
                }
                if armed {
                    let alert = Alert::new(targets, condition)?;
                    next.alerts.push(alert.clone());
                    added = Some(alert);
                } else {
                    next.alerts.retain(|alert| !matches(alert));
                }
            }
        }
        r.save(next)?;
        r.revision += 1;
        self.changed.notify_all();
        Ok(added)
    }

    pub fn reconnect(&self, aliases: &[String], wait: bool) -> Vec<Reconnect> {
        let mut r = self.readings.lock().unwrap();
        let Readings {
            hosts,
            retries,
            checking,
            ..
        } = &mut *r;
        let mut rows = Vec::new();
        let mut attempts = Vec::new();
        for host in hosts {
            if !aliases.is_empty() && !aliases.contains(&host.alias) {
                continue;
            }
            // A pending destination check can replace the retry and its reply channel.
            let validating = checking.contains_key(&host.alias);
            let outcome = if !validating
                && let Some(retry) = retries.get_mut(&host.alias)
                && host.failure.as_mut().is_some_and(|f| f.retry_now())
            {
                retry.reply = wait.then(|| {
                    let (send, recv) = mpsc::channel();
                    attempts.push((rows.len(), recv));
                    send
                });
                retry.wake.close();
                Outcome::Retrying
            } else if aliases.is_empty() {
                continue;
            } else if validating || host.failure.is_some() || host.last_seen.is_none() {
                Outcome::Connecting
            } else {
                Outcome::AlreadyOnline
            };
            rows.push(Reconnect {
                alias: host.alias.clone(),
                outcome,
                error: None,
            });
        }
        if rows.iter().any(|row| row.outcome == Outcome::Retrying) {
            r.revision += 1;
            self.changed.notify_all();
        }
        drop(r);
        let deadline = Instant::now() + StatusOptions::default().timeout;
        for (index, attempt) in attempts {
            let row = &mut rows[index];
            match attempt.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(Ok(())) => row.outcome = Outcome::Recovered,
                Ok(Err(message)) => {
                    row.outcome = Outcome::Failed;
                    row.error = Some(message);
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    row.outcome = Outcome::Failed;
                    row.error = Some("No longer monitored.".into());
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    row.error = Some("Timed out waiting for the connection.".into())
                }
            }
        }
        rows
    }

    async fn collect(
        self: Arc<Self>,
        alias: String,
        mut resolved: Option<io::Result<transport::Resolved>>,
    ) {
        let mut attempt: Option<mpsc::Sender<Result<(), String>>> = None;
        loop {
            let pending = {
                let r = self.readings.lock().unwrap();
                r.retries
                    .get(&alias)
                    .map(|control| (control.signal.clone(), control.at))
            };
            if let Some((signal, retry)) = pending {
                if let Some(at) = retry {
                    futures_lite::future::or(signal.closed(), async {
                        async_io::Timer::at(at).await;
                    })
                    .await;
                } else {
                    signal.closed().await;
                }
                // A timer and a request at the deadline must share the same attempt.
                let Some(control) = self.readings.lock().unwrap().retries.remove(&alias) else {
                    return;
                };
                attempt = control.reply;
            }
            let (send, recv) = async_channel::bounded(1);
            let connect = async {
                let config = match resolved.take() {
                    Some(config) => config?,
                    None => transport::resolve(&alias).await?,
                };
                {
                    let mut r = self.readings.lock().unwrap();
                    if r.resolve_destination(&alias, Some(&config)) {
                        r.revision += 1;
                        self.changed.notify_all();
                    }
                }
                monitor::run(alias.clone(), config, send).await
            };
            let (result, _) = futures_lite::future::zip(connect, async {
                while let Ok(mut sample) = recv.recv().await {
                    // Hold evidence until ssh -G confirms the destination. A
                    // changed destination cancels this task and its held sample.
                    loop {
                        let pending = self
                            .readings
                            .lock()
                            .unwrap()
                            .checking
                            .get(&alias)
                            .map(|check| check.resume.clone());
                        let Some(resume) = pending else { break };
                        let _ = resume.recv().await;
                    }
                    self.update(&alias, |host, settings| {
                        if let Some(rules) = settings.ignored.get(&alias) {
                            sample.apply_rules(rules);
                        }
                        sample.destination = host.destination;
                        host.observe(sample);
                    });
                    if let Some(reply) = attempt.take() {
                        let _ = reply.send(Ok(()));
                    }
                }
            })
            .await;
            let Err(error) = result else {
                return;
            };
            let (message, transient) = monitor::failure(&error);
            let delay = super::home()
                .and_then(|_| std::env::var("FLEETOP_TEST_RETRY_MS").ok())
                .and_then(|ms| ms.parse::<u32>().ok())
                .map(|ms| Duration::from_millis(ms.into()));
            self.update(&alias, |host, _| {
                host.connection_failed_at(message.into(), transient, Instant::now(), delay);
            });
            if let Some(reply) = attempt.take() {
                let _ = reply.send(Err(message.into()));
            }
        }
    }

    fn update(&self, alias: &str, change: impl FnOnce(&mut Snapshot, &Settings)) {
        let mut readings = self.readings.lock().unwrap();
        let Readings {
            hosts,
            document,
            confirmations,
            retries,
            checking,
            ..
        } = &mut *readings;
        let Some(host) = hosts.iter_mut().find(|h| h.alias == alias) else {
            return;
        };
        change(host, &document.settings);
        if let Some(failure) = &host.failure {
            retries.insert(alias.to_owned(), Retry::new(failure.retry_at));
        }
        let mut completed = Vec::new();
        for (index, alert) in document.alerts.iter().enumerate() {
            if !checking.contains_key(alias)
                && alert.watches(alias, &document.settings.organization)
            {
                let key = (alert.id.clone(), alias.to_owned());
                if let Some(trigger) = alert.observe(host, confirmations.entry(key).or_default()) {
                    completed.push((index, trigger));
                }
            }
        }
        if !completed.is_empty() {
            let mut next = document.clone();
            let count = completed.len();
            for (index, trigger) in completed {
                next.alerts[index].triggered = Some(trigger);
            }
            let sound = next
                .preferences
                .get("alert_sound")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            match readings.save(next) {
                Ok(()) => {
                    for _ in 0..count {
                        alerts::deliver(alias, sound);
                    }
                }
                Err(error) => eprintln!("Could not save alert for {alias}: {error}"),
            }
        }
        readings.revision += 1;
        self.changed.notify_all();
    }

    pub fn inventory(&self) -> (Vec<String>, Settings, u64) {
        let r = self.readings.lock().unwrap();
        (
            r.sources.aliases.clone(),
            r.document.settings.clone(),
            r.settings_revision,
        )
    }

    pub fn dashboard(&self, after: Option<u64>) -> (u64, Dashboard) {
        let (readings, _) = self
            .changed
            .wait_timeout_while(self.readings.lock().unwrap(), Duration::from_secs(1), |r| {
                Some(r.revision) == after
            })
            .unwrap();
        (
            readings.revision,
            Dashboard {
                run_id: self.run_id,
                hosts: readings.scoped(&[]).cloned().collect(),
                aliases: readings.sources.aliases.clone(),
                alerts: readings.document.alerts.clone(),
                settings: readings.document.settings.clone(),
                settings_revision: readings.settings_revision,
            },
        )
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
        options: &StatusOptions,
        mut probe: impl FnMut() -> io::Result<()>,
    ) -> io::Result<(u64, Status)> {
        let mut readings = self.readings.lock().unwrap();
        if after.is_none() {
            let Readings {
                hosts,
                retries,
                document,
                ..
            } = &mut *readings;
            let mut started = false;
            for host in hosts {
                if options.selects(aliases, &document.settings.organization, &host.alias)
                    && let Some(retry) = retries.get(&host.alias)
                    && host
                        .failure
                        .as_mut()
                        .is_some_and(|f| f.expedite(Instant::now()))
                {
                    retry.wake.close();
                    started = true;
                }
            }
            if started {
                readings.revision += 1;
                self.changed.notify_all();
            }
        }
        let started = Instant::now();
        loop {
            let remaining = options.timeout.saturating_sub(started.elapsed());
            let period = if aliases.is_empty() {
                remaining
            } else {
                remaining.min(Duration::from_millis(250))
            };
            let (guard, wait) = self
                .changed
                .wait_timeout_while(readings, period, |r| {
                    if let Some(after) = after {
                        return r.revision == after;
                    }
                    let now = OffsetDateTime::now_utc();
                    r.selected(aliases, options).any(|h| match &h.failure {
                        Some(f) => !f.can_retry_now(),
                        None => !eligible(h, now, requested),
                    })
                })
                .unwrap();
            if !wait.timed_out() || started.elapsed() >= options.timeout {
                return Ok(guard.status(aliases, options, requested, wait.timed_out()));
            }
            drop(guard);
            probe()?;
            readings = self.readings.lock().unwrap();
        }
    }

    pub fn refresh(
        &self,
        aliases: &[String],
        options: &StatusOptions,
        requested: Option<OffsetDateTime>,
    ) -> (u64, Status) {
        self.readings
            .lock()
            .unwrap()
            .status(aliases, options, requested, false)
    }
}

fn eligible(h: &Snapshot, now: OffsetDateTime, requested: Option<OffsetDateTime>) -> bool {
    h.live_at(now) && requested.is_none_or(|at| h.last_seen > Some(at))
}

impl StatusOptions {
    fn selects(&self, aliases: &[String], layout: &Organization, alias: &str) -> bool {
        (if aliases.is_empty() {
            !layout.hidden.contains(alias)
        } else {
            aliases.iter().any(|a| a == alias)
        }) && self.scope.matches(layout, alias)
    }
}

impl Readings {
    fn save(&mut self, next: Document) -> io::Result<()> {
        self.file.save(&next)?;
        if next.preferences != self.document.preferences {
            super::shortcut::configure(&next.preferences);
            self.updates.configure(&next.preferences);
        }
        self.confirmations.retain(|(id, alias), _| {
            next.alerts
                .iter()
                .any(|alert| alert.id == *id && alert.watches(alias, &next.settings.organization))
                && next.settings.ignored.get(alias) == self.document.settings.ignored.get(alias)
        });
        self.document = next;
        Ok(())
    }

    fn recheck_destinations(&mut self) {
        self.checking = self
            .hosts
            .iter()
            .map(|host| &host.alias)
            .chain(self.parked.keys())
            .map(|alias| (alias.clone(), DestinationCheck::new(alias.clone())))
            .collect();
    }

    fn checked_snapshot<'a>(&'a self, host: &'a Snapshot) -> &'a Snapshot {
        self.checking
            .get(&host.alias)
            .map_or(host, |check| &check.placeholder)
    }

    // A changed destination starts a new stream. Failed resolution also invalidates
    // the evidence, but must not reset a failing connection's retry budget.
    fn resolve_destination(&mut self, alias: &str, config: Option<&transport::Resolved>) -> bool {
        let Some(host) = self.hosts.iter_mut().find(|h| h.alias == alias) else {
            return false;
        };
        let failure = if let Some(config) = config {
            let previous = self
                .destinations
                .insert(alias.to_owned(), config.fingerprint);
            if previous == Some(config.fingerprint)
                || (previous.is_none() && host.failure.is_none())
            {
                return false;
            }
            self.retries.remove(alias);
            None
        } else {
            host.failure.take()
        };
        self.confirmations.retain(|(_, target), _| target != alias);
        *host = Snapshot {
            alias: alias.to_owned(),
            destination: self.revision + 1,
            failure,
            ..Default::default()
        };
        host.failure.is_none()
    }

    fn reconcile(&mut self) {
        let aliases = &self.sources.aliases;
        self.document
            .settings
            .organization
            .register(aliases.iter().map(String::as_str));
        // Deletion ends the old subscription even if the alias is later re-added.
        for leased in self.leases.values_mut() {
            leased.retain(|alias| aliases.contains(alias));
        }
        let needed = |alias: &String| {
            !self.document.settings.organization.hidden.contains(alias)
                || self.leases.values().any(|leased| leased.contains(alias))
        };
        // Only the connection belongs to a lease. Reopening a hidden alias
        // must observe the same retry deadline and remaining attempts.
        self.parked.retain(|alias, _| aliases.contains(alias));
        self.hosts.retain_mut(|h| {
            if !aliases.contains(&h.alias) {
                return false;
            }
            if needed(&h.alias) {
                return true;
            }
            if let Some(failure) = h.failure.take() {
                self.parked.insert(h.alias.clone(), failure);
            }
            false
        });
        self.checking.retain(|alias, _| {
            aliases.contains(alias) && (needed(alias) || self.parked.contains_key(alias))
        });
        self.confirmations
            .retain(|(_, alias), _| aliases.contains(alias) && needed(alias));
        self.destinations.retain(|alias, _| aliases.contains(alias));
        self.retries
            .retain(|alias, _| aliases.contains(alias) && needed(alias));
        for alias in aliases.iter().filter(|alias| needed(alias)) {
            if !self.hosts.iter().any(|h| h.alias == *alias) {
                let failure = self.parked.remove(alias);
                if let Some(failure) = &failure {
                    self.retries
                        .insert(alias.clone(), Retry::new(failure.retry_at));
                }
                self.hosts.push(Snapshot {
                    failure,
                    alias: alias.clone(),
                    destination: self.revision + 1,
                    ..Default::default()
                });
            }
        }
    }

    fn leased(&self) -> &[String] {
        // Each IPC connection owns one worker thread and at most one subscription.
        self.leases
            .get(&std::thread::current().id())
            .map_or(&[], Vec::as_slice)
    }

    fn scoped(&self, aliases: &[String]) -> impl Iterator<Item = &Snapshot> + Clone {
        let leased = self.leased();
        self.hosts
            .iter()
            .filter(move |h| {
                if aliases.is_empty() {
                    !self
                        .document
                        .settings
                        .organization
                        .hidden
                        .contains(&h.alias)
                } else {
                    leased.contains(&h.alias)
                }
            })
            .map(|h| self.checked_snapshot(h))
    }

    fn selected(
        &self,
        aliases: &[String],
        options: &StatusOptions,
    ) -> impl Iterator<Item = &Snapshot> + Clone {
        let layout = &self.document.settings.organization;
        self.scoped(aliases)
            .filter(move |h| options.selects(aliases, layout, &h.alias))
    }

    fn status(
        &self,
        aliases: &[String],
        options: &StatusOptions,
        requested: Option<OffsetDateTime>,
        timed_out: bool,
    ) -> (u64, Status) {
        let leased = self.leased();
        let removed = aliases
            .iter()
            .filter(|a| !leased.contains(a))
            .cloned()
            .collect();
        let now = OffsetDateTime::now_utc();
        let mut summary = Totals::default();
        let mut groups = BTreeMap::<String, Totals>::new();
        let settings = &self.document.settings;
        let mut servers = Vec::new();
        let mut device_data = BTreeMap::new();
        let mut ignore_targets = Vec::new();
        let mut has_free_evidence = false;
        let mut inspection = None;
        let mut live = Vec::new();
        for host in self.selected(aliases, options) {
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
            let devices = if options.free_only {
                let availability = selection.availability();
                has_free_evidence |= eligible && availability.has_evidence;
                availability.devices
            } else {
                host.gpus
                    .iter()
                    .filter(|gpu| !options.device_rows || selection.device(gpu))
                    .collect()
            };
            if eligible {
                live.push(host);
                if options.watch && matches!(options.jobs, Jobs::List { .. }) && !options.inspect {
                    ignore_targets.extend(
                        host.jobs(false)
                            .filter(|(p, _)| selection.process(p))
                            .filter_map(|(p, _)| IgnoreTarget::new(&host.alias, p)),
                    );
                }
                device_data.insert(
                    host.alias.clone(),
                    super::devices::DeviceData::new(host, &devices, &selection),
                );
            }
            if options.inspect && inspection.is_none() {
                inspection = Some(super::inspect::Inspection::new(
                    host,
                    eligible,
                    settings.organization.note(&host.alias),
                    options.history.then_some(now),
                ));
            }
            let mut server = Server::status(
                host,
                now,
                eligible,
                timed_out,
                options.jobs,
                &selection,
                &devices,
            );
            if eligible && options.cpu {
                let cpu = &host.cpu;
                server.cpu = Some(crate::model::Cpu {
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
            if options.free_only {
                server.diagnostics.retain(|d| match d.measurement {
                    Measurement::Inventory | Measurement::Processes => true,
                    Measurement::UsedMemory | Measurement::TotalMemory => {
                        options.filter.min_memory_mib.is_some()
                    }
                    _ => false,
                });
            }
            let group = settings.organization.original_group(&host.alias);
            let totals = groups.entry(group.to_owned()).or_default();
            if host.failure.is_some() || eligible {
                summary.observe_at(host, now);
                totals.observe_at(host, now);
            }
            if let Jobs::Rules { full_command } = options.jobs {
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
                    server.rules.push(RuleRow {
                        alias: host.alias.clone(),
                        id: rule.id.clone(),
                        user: rule.user.clone(),
                        program: rule.program.clone(),
                        status: state,
                        command,
                    });
                }
            }
            servers.push(server);
        }
        let users = crate::users::summarize(live.into_iter());
        (
            self.revision,
            Status {
                servers,
                has_free_evidence,
                removed,
                inspection,
                device_data,
                ignore_targets,
                summary,
                users,
                groups,
            },
        )
    }
}
