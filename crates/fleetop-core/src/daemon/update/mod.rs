mod install;
pub(super) use install::run as install;
mod release;
#[cfg(test)]
mod tests;

pub use release::{DISTRIBUTION, RELEASES};

use serde::{Deserialize, Serialize};
use std::{
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

pub(super) fn align_installation() -> std::io::Result<()> {
    let mut client = if let Some(client) = super::Client::connect()? {
        client
    } else if release::alignment_tag()
        .map_err(std::io::Error::other)?
        .is_some()
    {
        super::Client::start()?
    } else {
        return Ok(());
    };
    client.update(Action::Align)?;
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateMode {
    Manual,
    #[default]
    #[serde(other)]
    Automatic,
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq)]
pub enum Action {
    Check,
    Stage,
    Reopen,
    Align,
    Status,
}

#[derive(Clone, Default, Deserialize, Serialize, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    #[default]
    Idle,
    Checking,
    Available,
    Current,
    Downloading,
    Staged,
    Failed,
}

#[derive(Clone, Default, Deserialize, Serialize, PartialEq, Debug)]
pub struct Status {
    pub phase: Phase,
    pub version: Option<String>,
    pub notes: Option<String>,
    pub package: Option<String>,
    pub waiting_for_background: bool,
    pub requested: bool,
    #[serde(default)]
    pub restart_desktop: bool,
    pub received: u64,
    pub total: Option<u64>,
    pub error: Option<String>,
}

impl Status {
    pub fn busy(&self) -> bool {
        matches!(self.phase, Phase::Checking | Phase::Downloading)
    }
}

trait Source: Send + Sync {
    fn attempted(&self, _: &str) -> bool {
        false
    }
    fn automatic(&self) -> bool;
    fn latest(&self) -> anyhow::Result<Option<release::Release>>;
    fn download(
        &self,
        tag: &str,
        progress: &dyn Fn(u64, Option<u64>),
    ) -> anyhow::Result<Vec<release::Verified>>;
}

struct Github;
impl Source for Github {
    fn attempted(&self, tag: &str) -> bool {
        DISTRIBUTION && release::attempted(tag)
    }
    fn automatic(&self) -> bool {
        DISTRIBUTION
    }
    fn latest(&self) -> anyhow::Result<Option<release::Release>> {
        release::check()
    }
    fn download(
        &self,
        tag: &str,
        progress: &dyn Fn(u64, Option<u64>),
    ) -> anyhow::Result<Vec<release::Verified>> {
        release::download(tag, progress)
    }
}

#[derive(Default)]
struct Clients {
    count: usize,
    watches: usize,
    reserved: bool,
    quiet_since: Option<Instant>,
}

impl Clients {
    fn connect(&mut self) -> bool {
        if self.reserved {
            return false;
        }
        self.count += 1;
        true
    }

    fn disconnect(&mut self, now: Instant) {
        self.count -= 1;
        self.quiet_since = Some(now);
    }

    fn staged(&mut self, now: Instant) {
        self.quiet_since = Some(now);
    }

    // At final authorization the installer itself owns one connection.
    fn ready(&self, requested: bool, installer: usize, now: Instant) -> bool {
        if requested {
            return self.count == installer + self.watches;
        }
        self.count == installer
            && self
                .quiet_since
                .is_some_and(|since| now.duration_since(since) >= Duration::from_secs(300))
    }
}

pub(super) struct Activity {
    updates: Arc<Updates>,
    watching: bool,
}

impl Activity {
    pub(super) fn set_watch(&mut self, watching: bool) {
        if self.watching == watching {
            return;
        }
        let mut state = self.updates.state.lock().unwrap();
        if watching {
            state.clients.watches += 1;
        } else {
            state.clients.watches -= 1;
        }
        self.watching = watching;
    }
}

impl Drop for Activity {
    fn drop(&mut self) {
        let mut state = self.updates.state.lock().unwrap();
        if self.watching {
            state.clients.watches -= 1;
        }
        state.clients.disconnect(Instant::now());
    }
}

#[derive(Default)]
struct State {
    clients: Clients,
    staged: Option<Vec<release::Verified>>,
    pending_alignment: bool,
    helper: Option<std::path::PathBuf>,
    requested: Option<Action>,
    reopen: bool,
    disabled: bool,
    mode: UpdateMode,
    status: Status,
}

pub(super) struct Updates {
    state: Mutex<State>,
    source: Arc<dyn Source>,
}

impl Updates {
    fn new(source: Arc<dyn Source>, mode: UpdateMode) -> Arc<Self> {
        Arc::new(Self {
            source,
            state: Mutex::new(State {
                mode,
                ..State::default()
            }),
        })
    }

    pub(super) fn start(preferences: &serde_json::Map<String, serde_json::Value>) -> Arc<Self> {
        let updates = Self::new(Arc::new(Github), UpdateMode::default());
        updates.configure(preferences);
        if std::env::args_os()
            .nth(2)
            .is_some_and(|arg| arg == "rollback")
        {
            updates.state.lock().unwrap().status = Status {
                phase: Phase::Failed,
                error: Some(format!(
                    "Update failed. Fleetop restored version {}.",
                    crate::VERSION
                )),
                ..Default::default()
            };
        }
        if super::home().is_some() {
            let mut state = updates.state.lock().unwrap();
            state.disabled = true;
            if state.status.error.is_none() {
                state.status = Status {
                    phase: Phase::Failed,
                    error: Some("Updates are disabled in an isolated session.".into()),
                    ..Default::default()
                };
            }
        } else {
            let weak = Arc::downgrade(&updates);
            thread::spawn(move || {
                // Give a client starting the resident for --check the first request.
                thread::sleep(Duration::from_secs(30));
                loop {
                    let Some(updates) = weak.upgrade() else {
                        return;
                    };
                    if release::due() {
                        updates.scheduled();
                    } else if updates.state.lock().unwrap().status.phase == Phase::Failed {
                        updates.retry_download();
                    }
                    drop(updates);
                    thread::sleep(Duration::from_secs(3600));
                }
            });
        }
        updates
    }

    pub(super) fn configure(
        self: &Arc<Self>,
        preferences: &serde_json::Map<String, serde_json::Value>,
    ) {
        let mut state = self.state.lock().unwrap();
        let mode = preferences
            .get("updates")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        if mode != state.mode {
            state.mode = mode;
            drop(state);
            self.retry_download();
        }
    }

    fn retry_download(self: &Arc<Self>) {
        let mut state = self.state.lock().unwrap();
        if state.mode == UpdateMode::Automatic
            && !state.disabled
            && !state.status.busy()
            && state.staged.is_none()
            && let Some(tag) = state.status.version.clone()
            && self.source.automatic()
            && !self.source.attempted(&tag)
        {
            state.downloading();
            let updates = self.clone();
            thread::spawn(move || updates.download(tag));
        }
    }

    pub(super) fn connect(self: &Arc<Self>) -> Option<Activity> {
        self.state
            .lock()
            .unwrap()
            .clients
            .connect()
            .then(|| Activity {
                updates: self.clone(),
                watching: false,
            })
    }

    pub(super) fn clients(&self) -> usize {
        self.state.lock().unwrap().clients.count
    }

    pub(super) fn watch(self: &Arc<Self>) {
        if !DISTRIBUTION || super::home().is_some() {
            return;
        }
        let weak = Arc::downgrade(self);
        thread::spawn(move || {
            while let Some(updates) = weak.upgrade() {
                thread::sleep(Duration::from_secs(1));
                let pending = {
                    let mut state = updates.state.lock().unwrap();
                    !state.status.busy() && std::mem::take(&mut state.pending_alignment)
                };
                if pending {
                    updates.request(Action::Align);
                }
                // Wait for the requesting CLI to print its result and release its executable, too.
                if let Err(error) = updates.install() {
                    let mut state = updates.state.lock().unwrap();
                    state.staged = None;
                    state.helper = None;
                    state.fail(
                        error,
                        "Could not install the update. Try again or download manually.",
                    );
                }
            }
        });
    }

    fn install(&self) -> anyhow::Result<()> {
        let (package, tag, reopen) = {
            let state = self.state.lock().unwrap();
            let Some(package) = state.installable(0) else {
                return Ok(());
            };
            (
                package
                    .iter()
                    .map(|p| {
                        Ok(release::Verified {
                            file: p.file.try_clone()?,
                            name: p.name.clone(),
                        })
                    })
                    .collect::<std::io::Result<Vec<_>>>()?,
                state.status.version.clone().unwrap(),
                state.reopen,
            )
        };
        let prepared = install::prepare(
            super::installation::Installed::all()?,
            package,
            &tag,
            reopen,
        )?;
        let (work, mut command) = {
            let mut state = self.state.lock().unwrap();
            if state.installable(0).is_none()
                || state.status.version.as_ref() != Some(&tag)
                || state.reopen != reopen
            {
                return Ok(());
            }
            let Some((work, command)) = prepared else {
                // A client was added or removed after verification. Fetch the new
                // set without consuming the rollback marker for this version.
                state.staged = None;
                state.downloading();
                drop(state);
                self.download(tag);
                return Ok(());
            };
            state.helper = Some(work[0].path().canonicalize()?);
            (work, command)
        };
        command.stderr(std::process::Stdio::null());
        #[cfg(windows)]
        let mut helper = crate::process::spawn(&mut command)?;
        #[cfg(unix)]
        let mut helper = command.spawn()?;
        // The helper outlives this process on success. Otherwise we still own the staging directory.
        helper.wait()?;
        drop(work);
        anyhow::ensure!(
            self.state.lock().unwrap().helper.take().is_none(),
            "Installer did not acquire the handoff"
        );
        Ok(())
    }

    pub(super) fn authorize(&self, work: &std::path::Path) -> bool {
        let mut state = self.state.lock().unwrap();
        if let Some(home) = super::home() {
            state.clients.reserved = state.clients.ready(true, 1, Instant::now())
                && home
                    .canonicalize()
                    .is_ok_and(|home| work.starts_with(home.join("test-install")));
            return state.clients.reserved;
        }
        if state.helper.as_deref() != Some(work) {
            return false;
        }
        if state.installable(1).is_none() {
            state.helper = None;
            return false;
        }
        if !state
            .status
            .version
            .as_deref()
            .is_some_and(|tag| release::record_attempt(tag).is_ok())
        {
            return false;
        }
        state.helper = None;
        state.clients.reserved = true;
        true
    }

    pub(super) fn release(&self) {
        self.state.lock().unwrap().clients.reserved = false;
    }

    fn scheduled(self: &Arc<Self>) {
        self.begin(Action::Check, true);
    }

    pub(super) fn request(self: &Arc<Self>, action: Action) -> Status {
        if action == Action::Align {
            if DISTRIBUTION
                && super::home().is_none()
                && let Ok(Some(tag)) = release::alignment_tag()
            {
                self.align(tag);
            }
            return self.state.lock().unwrap().snapshot();
        }
        self.begin(action, false)
    }

    fn align(self: &Arc<Self>, tag: String) {
        let mut state = self.state.lock().unwrap();
        if state.status.busy() || state.helper.is_some() {
            state.pending_alignment = true;
            return;
        }
        state.requested.get_or_insert(Action::Align);
        if state.staged.is_some() && state.status.version.as_ref() == Some(&tag) {
            return;
        }
        state.staged = None;
        state.status = Status {
            version: Some(tag.clone()),
            ..Default::default()
        };
        state.downloading();
        let updates = self.clone();
        thread::spawn(move || updates.download(tag));
    }

    fn begin(self: &Arc<Self>, action: Action, scheduled: bool) -> Status {
        let mut state = self.state.lock().unwrap();
        if action == Action::Reopen {
            let status = state.snapshot();
            if status.restart_desktop && !state.reopen {
                state.reopen = true;
                // A desktop may have opened after the helper's plan was written.
                state.helper = None;
            }
            return status;
        }
        if action == Action::Status || state.disabled {
            return state.snapshot();
        }
        if action == Action::Stage {
            state.requested = Some(action);
        }
        if state.status.busy() || state.staged.is_some() {
            return state.snapshot();
        }
        let updates = self.clone();
        if action == Action::Stage
            && let Some(tag) = state.status.version.clone()
        {
            state.downloading();
            thread::spawn(move || updates.download(tag));
        } else {
            state.status = Status {
                phase: Phase::Checking,
                ..Default::default()
            };
            thread::spawn(move || updates.check(scheduled));
        }
        state.snapshot()
    }

    fn check(&self, scheduled: bool) {
        let result = self.source.latest();
        let mut state = self.state.lock().unwrap();
        match result {
            Ok(Some(release)) => {
                state.status.version = Some(release.tag_name.clone());
                state.status.notes = release.body;
                state.status.phase = Phase::Available;
                if state.requested.is_none() && self.source.attempted(&release.tag_name) {
                    state.status.phase = Phase::Failed;
                    state.status.error = Some(format!(
                        "Fleetop {} could not be installed. Version {} is still running. Retry the update manually.",
                        release.tag_name,
                        crate::VERSION
                    ));
                    return;
                }
                if state.requested.is_some()
                    || (scheduled && state.mode == UpdateMode::Automatic && self.source.automatic())
                {
                    state.downloading();
                    drop(state);
                    self.download(release.tag_name);
                }
            }
            Ok(None) => {
                state.status.phase = Phase::Current;
                state.requested = None;
            }
            Err(error) => state.fail(error, "Could not check for updates. Try again later."),
        }
    }

    fn download(&self, tag: String) {
        let result = self.source.download(&tag, &|received, total| {
            let mut state = self.state.lock().unwrap();
            state.status.received = received;
            state.status.total = total;
        });
        let mut state = self.state.lock().unwrap();
        match result {
            Ok(package) => {
                state.status.total = Some(state.status.received);
                state.status.package = Some(
                    package
                        .iter()
                        .map(|p| p.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                );
                state.staged = Some(package);
                state.clients.staged(Instant::now());
                state.status.phase = Phase::Staged;
            }
            Err(error) => state.fail(
                error,
                "Could not download the update. Try again or download manually.",
            ),
        }
    }
}

impl State {
    // The installer must recheck eligibility at the point of handoff, not when
    // a scheduled check or a potentially long download began.
    fn handoff(&self, foreground: bool) -> Option<&[release::Verified]> {
        if self.requested.is_some() || (!foreground && self.mode == UpdateMode::Automatic) {
            self.staged.as_deref()
        } else {
            None
        }
    }

    fn installable(&self, installer: usize) -> Option<&[release::Verified]> {
        let manual = self.requested == Some(Action::Stage);
        if !self.clients.ready(manual, installer, Instant::now()) {
            return None;
        }
        self.handoff(false)
    }

    fn snapshot(&self) -> Status {
        let mut status = self.status.clone();
        status.requested = self.handoff(true).is_some();
        status.restart_desktop = status.requested && self.requested == Some(Action::Stage);
        status.waiting_for_background = self.handoff(false).is_some() && !status.restart_desktop;
        status
    }

    fn downloading(&mut self) {
        self.status.phase = Phase::Downloading;
        self.status.error = None;
        self.status.received = 0;
        self.status.total = None;
    }

    fn fail(&mut self, error: anyhow::Error, fallback: &'static str) {
        self.requested = None;
        if std::mem::take(&mut self.reopen) {
            // Preparation failed before the helper took responsibility for the desktop.
            thread::spawn(|| {
                if let Err(error) = super::tray::show() {
                    eprintln!("Cannot reopen Fleetop: {error}");
                }
            });
        }
        self.status.phase = Phase::Failed;
        self.status.error = Some(release::failure_message(error, fallback));
    }
}
