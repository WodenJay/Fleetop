mod demand;
pub(super) use demand::Viewer;
mod destination;

use super::{
    Alert, AlertTarget, IgnoreTarget, Info, Monitoring, Settings, Status, StatusOptions, alerts,
    document::{Document, Fields},
    session::Scope,
    status::eligible,
};
use crate::{
    inventory::{self, Sources},
    model::Snapshot,
    monitor,
    settings::SettingsFile,
    transport,
};
use async_executor::LocalExecutor;
use destination::{Destinations, Recheck};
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

pub(super) type Pending = (Change, async_channel::Sender<Result<u64, String>>);

type Resolution = (String, io::Result<transport::Resolved>);

struct Readings {
    updates: Arc<super::update::Updates>,
    document: Document,
    file: SettingsFile,
    confirmations: HashMap<(String, String), crate::model::Confirmation>,
    sources: Sources,
    destinations: Destinations,
    settings_revision: u64,
    leases: HashMap<std::thread::ThreadId, Vec<String>>,
    hosts: Vec<Snapshot>,
    clients: usize,
    streams: HashMap<String, demand::Stream>,
    retries: HashMap<String, Retry>,
    revision: u64,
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
            updates: super::update::Updates::start(&document.preferences),
            document,
            file,
            confirmations: HashMap::new(),
            sources,
            destinations: Destinations::default(),
            // A write queued before replacement must not match the new run.
            settings_revision: run_id,
            leases: HashMap::new(),
            retries: HashMap::new(),
            hosts: Vec::new(),
            clients: 0,
            streams: HashMap::new(),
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
        let mut monitoring = self.readings.lock().unwrap().document.settings.monitoring();
        let mut checks = HashMap::<String, _>::new();
        let mut results = async_channel::unbounded::<Resolution>();
        let mut resolved = HashMap::new();
        let mut tick = async_io::Timer::interval(Duration::from_secs(1));
        loop {
            {
                let readings = self.readings.lock().unwrap();
                // The selected probes are part of the remote script. Cancel the
                // previous collectors before starting their replacements.
                if monitoring != readings.document.settings.monitoring() {
                    monitoring = readings.document.settings.monitoring();
                    tasks.clear();
                }
                let active = |alias: &String| readings.hosts.iter().any(|h| &h.alias == alias);
                tasks.retain(|alias, _| !resolved.contains_key(alias) && active(alias));
                checks.retain(|alias, _| readings.destinations.checking(alias) && active(alias));
                for host in &readings.hosts {
                    if readings.destinations.checking(&host.alias) {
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
                        executor.spawn(self.clone().collect(
                            host.alias.clone(),
                            resolved.remove(&host.alias),
                            monitoring,
                        ))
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
                    match r.finish_recheck(&alias, config.as_ref().ok()) {
                        Recheck::Obsolete => continue,
                        Recheck::Replace => {
                            resolved.insert(alias, config);
                        }
                        Recheck::Resume => {}
                    }
                    r.revision += 1;
                    self.changed.notify_all();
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
            next.settings.monitoring = next.settings.monitoring.or(r.document.settings.monitoring);
            next.settings.lazy_stream = next
                .settings
                .lazy_stream
                .or(r.document.settings.lazy_stream);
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
                r.document.settings.monitoring().require_gpu()?;
                let (job, ignored) = r
                    .hosts
                    .iter()
                    .find(|h| h.alias == alias)
                    .map(|h| r.destinations.checked_snapshot(h))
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
                if armed {
                    next.settings.monitoring().require_gpu()?;
                }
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
            destinations,
            ..
        } = &mut *r;
        let mut rows = Vec::new();
        let mut attempts = Vec::new();
        for host in hosts {
            if !aliases.is_empty() && !aliases.contains(&host.alias) {
                continue;
            }
            // A pending destination check can replace the retry and its reply channel.
            let validating = destinations.checking(&host.alias);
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
        monitoring: Monitoring,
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
                monitor::run(alias.clone(), config, monitoring, send, || {
                    self.readings.lock().unwrap().open_stream(&alias)
                })
                .await
            };
            let (result, _) = futures_lite::future::zip(connect, async {
                while let Ok(event) = recv.recv().await {
                    let sample = match event {
                        monitor::Update::Ready(ticket) => {
                            self.ready(&alias, ticket);
                            continue;
                        }
                        monitor::Update::Sample(sample) => sample,
                    };
                    // Hold evidence until ssh -G confirms the destination. A
                    // changed destination cancels this task and its held sample.
                    loop {
                        let pending = self.readings.lock().unwrap().destinations.pending(&alias);
                        let Some(resume) = pending else { break };
                        let _ = resume.recv().await;
                    }
                    self.update(&alias, Ok(sample));
                    if let Some(reply) = attempt.take() {
                        let _ = reply.send(Ok(()));
                    }
                }
            })
            .await;
            let Err(error) = result else {
                return;
            };
            let failure = monitor::failure(&error);
            let message = failure.message;
            self.update(&alias, Err(failure));
            if let Some(reply) = attempt.take() {
                let _ = reply.send(Err(message.into()));
            }
        }
    }

    fn update(&self, alias: &str, reading: Result<Box<monitor::Reading>, monitor::Failure>) {
        let mut readings = self.readings.lock().unwrap();
        let Readings {
            hosts,
            streams,
            document,
            confirmations,
            retries,
            destinations,
            ..
        } = &mut *readings;
        let Some(host) = hosts.iter_mut().find(|h| h.alias == alias) else {
            return;
        };
        let evidence = match reading {
            Ok(mut sample) => {
                let Some(stream) = streams.get(alias) else {
                    return;
                };
                if let Some(rules) = document.settings.ignored.get(alias) {
                    sample.latest.apply_rules(rules);
                }
                sample.latest.destination = host.destination;
                let live = stream.apply(*sample, host);
                document.settings.monitoring().restrict(host);
                live
            }
            Err(monitor::Failure { message, transient }) => {
                streams.remove(alias);
                // A transport failure breaks the streak, a planned CPU probe
                // change on the same destination does not.
                confirmations.retain(|(_, target), _| target != alias);
                let delay = super::home()
                    .and_then(|_| std::env::var("FLEETOP_TEST_RETRY_MS").ok())
                    .and_then(|ms| ms.parse::<u32>().ok())
                    .map(|ms| Duration::from_millis(ms.into()));
                host.connection_failed_at(message.into(), transient, Instant::now(), delay);
                false
            }
        };
        if let Some(failure) = &host.failure {
            retries.insert(alias.to_owned(), Retry::new(failure.retry_at));
        }
        let mut completed = Vec::new();
        for (index, alert) in document.alerts.iter().enumerate() {
            if evidence
                && document.settings.monitoring().gpu()
                && !destinations.checking(alias)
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
                hosts: readings.scoped(None).cloned().collect(),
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
                .filter(|h| readings.connected(&h.alias))
                .count(),
            reconnecting: hosts
                .iter()
                .filter(|h| {
                    !readings.connected(&h.alias)
                        && h.failure.as_ref().is_some_and(|f| f.retry_at.is_some())
                })
                .count(),
        }
    }

    pub fn status(
        &self,
        scope: &Scope,
        after: Option<u64>,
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
                if options.selects(&scope.aliases, &document.settings.organization, &host.alias)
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
            let period = if scope.aliases.is_empty() {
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
                    r.selected(scope, options).any(|h| match &h.failure {
                        Some(f) => !f.can_retry_now(),
                        None => r.waking(&h.alias) || !eligible(h, now, scope.requested),
                    })
                })
                .unwrap();
            if !wait.timed_out() || started.elapsed() >= options.timeout {
                return Ok(guard.status(scope, options, wait.timed_out()));
            }
            drop(guard);
            probe()?;
            readings = self.readings.lock().unwrap();
        }
    }

    pub fn refresh(&self, scope: &Scope, options: &StatusOptions) -> (u64, Status) {
        self.readings.lock().unwrap().status(scope, options, false)
    }
}

impl Readings {
    fn save(&mut self, next: Document) -> io::Result<()> {
        self.file.save(&next)?;
        if next.preferences != self.document.preferences {
            super::shortcut::configure(&next.preferences);
            self.updates.configure(&next.preferences);
        }
        let monitoring = next.settings.monitoring();
        let previous = self.document.settings.monitoring();
        if monitoring != previous {
            self.streams.clear();
            for host in &mut self.hosts {
                monitoring.restrict(host);
                // A newly enabled probe has no fresh evidence yet.
                if previous != Monitoring::Both {
                    host.last_seen = None;
                }
            }
        }
        self.confirmations.retain(|(id, alias), _| {
            monitoring.gpu()
                && next.alerts.iter().any(|alert| {
                    alert.id == *id && alert.watches(alias, &next.settings.organization)
                })
                && next.settings.ignored.get(alias) == self.document.settings.ignored.get(alias)
        });
        self.document = next;
        self.refresh_streams();
        Ok(())
    }

    fn leased(&self, scope: &Scope) -> &[String] {
        self.leases.get(&scope.client).map_or(&[], Vec::as_slice)
    }

    fn scoped(&self, lease: Option<&[String]>) -> impl Iterator<Item = &Snapshot> {
        let hidden = &self.document.settings.organization.hidden;
        self.hosts
            .iter()
            .filter(move |h| match lease {
                Some(aliases) => aliases.contains(&h.alias),
                None => !hidden.contains(&h.alias),
            })
            .map(|h| self.destinations.checked_snapshot(h))
    }

    fn selected(&self, scope: &Scope, options: &StatusOptions) -> impl Iterator<Item = &Snapshot> {
        let layout = &self.document.settings.organization;
        let lease = (!scope.aliases.is_empty()).then(|| self.leased(scope));
        self.scoped(lease)
            .filter(move |h| options.scope.matches(layout, &h.alias))
    }

    fn status(&self, scope: &Scope, options: &StatusOptions, timed_out: bool) -> (u64, Status) {
        let leased = self.leased(scope);
        let removed = scope
            .aliases
            .iter()
            .filter(|a| !leased.contains(a))
            .cloned()
            .collect();
        let report = Status::collect(
            self.selected(scope, options),
            &self.document.settings,
            options,
            scope.requested,
            timed_out,
            removed,
        );
        (self.revision, report)
    }
}
