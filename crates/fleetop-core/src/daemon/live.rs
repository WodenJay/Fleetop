use super::{
    Alert, AlertTarget, IgnoreTarget, Info, Status, StatusOptions, alerts, status::eligible,
};
use crate::{
    inventory::{self, Sources},
    model::Snapshot,
    monitor,
    settings::{Organization, SettingsFile},
    transport,
};
use async_executor::LocalExecutor;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io,
    sync::{Arc, Condvar, Mutex, mpsc},
    time::{Duration, Instant},
};
use time::OffsetDateTime;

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
        let report = Status::collect(
            self.selected(aliases, options),
            &self.document.settings,
            options,
            requested,
            timed_out,
            removed,
        );
        (self.revision, report)
    }
}
