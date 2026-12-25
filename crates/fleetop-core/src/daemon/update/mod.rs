mod clients;
pub mod history;
mod install;
pub use install::Handoff;
pub(super) use install::run as install;
mod release;
#[cfg(test)]
mod tests;

pub use release::{DISTRIBUTION, RELEASES};

use super::Component;
pub(super) use clients::Activity;
use clients::Clients;
use serde::{Deserialize, Serialize};
use std::{
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

/// A watch can outlive a CLI replacement in another terminal.
pub fn newer_cli() -> std::io::Result<Option<std::path::PathBuf>> {
    if !DISTRIBUTION || super::home().is_some() {
        return Ok(None);
    }
    let _lock = super::startup_lock()?;
    Ok(Component::Cli
        .installed()?
        .filter(|cli| {
            semver::Version::parse(&cli.version)
                .is_ok_and(|version| version > semver::Version::parse(crate::VERSION).unwrap())
        })
        .map(|cli| cli.path))
}

/// Registration is updated before startup probes. Only return the installed
/// executable once the installer has released its rollback lock.
pub fn wait_for_cli(tag: &str) -> std::io::Result<std::path::PathBuf> {
    use std::{env, io};
    let path = env::current_exe()?;
    let version = tag.strip_prefix('v').ok_or(io::ErrorKind::InvalidInput)?;
    let deadline = Instant::now() + Duration::from_secs(90);
    loop {
        {
            let _lock = super::startup_lock()?;
            if let Some(cli) = Component::Cli.installed()?
                && cli.version == version
                && cli.path == path
            {
                return Ok(path);
            }
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "CLI update did not finish. Run fleetop update to retry.",
            ));
        }
        thread::sleep(Duration::from_millis(200));
    }
}

impl Component {
    pub(super) fn preference(self) -> &'static str {
        match self {
            Self::Gui => "updates",
            Self::Cli => "cli_updates",
        }
    }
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
    SetMode(UpdateMode),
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
    #[serde(default)]
    pub mode: UpdateMode,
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
    pub(super) fn failed(error: String) -> Self {
        Self {
            phase: Phase::Failed,
            error: Some(error),
            ..Self::default()
        }
    }

    pub fn busy(&self) -> bool {
        matches!(self.phase, Phase::Checking | Phase::Downloading)
    }
}

trait Source: Send + Sync {
    fn attempted(&self, _: Component, _: &str) -> bool {
        false
    }
    fn automatic(&self) -> bool;
    fn latest(&self, component: Component) -> anyhow::Result<Option<release::Release>>;
    fn download(
        &self,
        component: Component,
        tag: &str,
        progress: &dyn Fn(u64, Option<u64>),
    ) -> anyhow::Result<release::Verified>;
}

struct Github;
impl Source for Github {
    fn attempted(&self, component: Component, tag: &str) -> bool {
        DISTRIBUTION && release::attempted(component, tag)
    }
    fn automatic(&self) -> bool {
        DISTRIBUTION
    }
    fn latest(&self, component: Component) -> anyhow::Result<Option<release::Release>> {
        release::check(component)
    }
    fn download(
        &self,
        component: Component,
        tag: &str,
        progress: &dyn Fn(u64, Option<u64>),
    ) -> anyhow::Result<release::Verified> {
        release::download(component, tag, progress)
    }
}

pub(super) struct Updates {
    clients: Arc<Mutex<Clients>>,
    cli: Arc<Target>,
    gui: Arc<Target>,
}

impl Updates {
    fn new(source: Arc<dyn Source>) -> Arc<Self> {
        let clients = Arc::new(Mutex::new(Clients::default()));
        Arc::new(Self {
            cli: Target::new(Component::Cli, source.clone(), clients.clone()),
            gui: Target::new(Component::Gui, source, clients.clone()),
            clients,
        })
    }

    pub(super) fn start(preferences: &serde_json::Map<String, serde_json::Value>) -> Arc<Self> {
        let updates = Self::new(Arc::new(Github));
        updates.configure(preferences);
        let rollback = std::env::args().nth(2).as_deref() == Some("rollback");
        for target in [&updates.gui, &updates.cli] {
            let mut state = target.state.lock().unwrap();
            if rollback && std::env::args().nth(3).as_deref() == Some(target.component.preference())
            {
                state.status =
                    Status::failed("Update failed. Fleetop restored the previous version.".into());
            }
            if super::home().is_some() {
                state.disabled = true;
                if state.status.error.is_none() {
                    state.status =
                        Status::failed("Updates are disabled in an isolated session.".into());
                }
            }
        }
        updates
    }

    pub(super) fn configure(&self, preferences: &serde_json::Map<String, serde_json::Value>) {
        for target in [&self.cli, &self.gui] {
            let mode = preferences
                .get(target.component.preference())
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            target.configure(mode);
        }
    }

    pub(super) fn connect(&self) -> Option<Activity> {
        Activity::connect(&self.clients)
    }

    pub(super) fn clients(&self) -> usize {
        self.clients.lock().unwrap().count
    }

    pub(super) fn release(&self) {
        self.clients.lock().unwrap().reserved = false;
    }

    pub(super) fn request(&self, component: Component, action: Action) -> Status {
        // Lock in a fixed order. Restarting the resident must never discard
        // another manual request after acknowledging its verified package.
        let mut cli = self.cli.state.lock().unwrap();
        let mut gui = self.gui.state.lock().unwrap();
        let (target, state, other) = match component {
            Component::Cli => (&self.cli, &mut cli, &gui),
            Component::Gui => (&self.gui, &mut gui, &cli),
        };
        match action {
            Action::Stage if other.requested => {
                Status::failed("Another update is in progress. Try again when it finishes.".into())
            }
            Action::SetMode(_) => Status {
                mode: state.mode,
                ..Default::default()
            },
            _ => target.begin(state, action, false),
        }
    }

    pub(super) fn authorize(&self, work: &std::path::Path) -> bool {
        if let Some(home) = super::home() {
            let mut clients = self.clients.lock().unwrap();
            clients.reserved = clients.ready(Component::Gui, true, 1, Instant::now())
                && home
                    .canonicalize()
                    .is_ok_and(|home| work.starts_with(home.join("test-install")));
            return clients.reserved;
        }
        self.cli.authorize(work) || self.gui.authorize(work)
    }

    pub(super) fn watch(self: &Arc<Self>) {
        if super::home().is_some() {
            return;
        }
        let weak = Arc::downgrade(self);
        thread::spawn(move || {
            let mut next = Instant::now() + Duration::from_secs(30);
            while let Some(updates) = weak.upgrade() {
                thread::sleep(Duration::from_secs(1));
                let scheduled = Instant::now() >= next;
                if scheduled {
                    next = Instant::now() + Duration::from_secs(3600);
                }
                for target in [&updates.cli, &updates.gui] {
                    if scheduled {
                        if release::due(target.component) {
                            target.scheduled();
                        } else if target.state.lock().unwrap().status.phase == Phase::Failed {
                            target.retry_download();
                        }
                    }
                    if DISTRIBUTION && let Err(error) = target.install() {
                        let mut state = target.state.lock().unwrap();
                        state.staged = None;
                        state.helper = None;
                        state.fail(
                            error,
                            "Could not install the update. Try again or download manually.",
                        );
                    }
                }
            }
        });
    }
}

#[derive(Default)]
struct State {
    staged: Option<release::Verified>,
    helper: Option<std::path::PathBuf>,
    requested: bool,
    reopen: bool,
    disabled: bool,
    mode: UpdateMode,
    status: Status,
}

struct Target {
    component: Component,
    clients: Arc<Mutex<Clients>>,
    state: Mutex<State>,
    source: Arc<dyn Source>,
}

impl Target {
    fn new(
        component: Component,
        source: Arc<dyn Source>,
        clients: Arc<Mutex<Clients>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            component,
            clients,
            source,
            state: Mutex::default(),
        })
    }

    fn configure(self: &Arc<Self>, mode: UpdateMode) {
        let mut state = self.state.lock().unwrap();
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
            && !self.source.attempted(self.component, &tag)
        {
            state.downloading();
            let updates = self.clone();
            thread::spawn(move || updates.download(tag));
        }
    }

    fn ready(&self, state: &State, installer: usize) -> bool {
        self.clients.lock().unwrap().ready(
            self.component,
            state.requested,
            installer,
            Instant::now(),
        )
    }

    fn install(&self) -> anyhow::Result<()> {
        let (package, tag, trigger) = {
            let state = self.state.lock().unwrap();
            if !self.ready(&state, 0) {
                return Ok(());
            }
            let Some(package) = state.handoff(false) else {
                return Ok(());
            };
            (
                release::Verified {
                    file: package.file.try_clone()?,
                    name: package.name.clone(),
                },
                state.status.version.clone().unwrap(),
                state.trigger(),
            )
        };
        let (work, mut command) = install::prepare(
            self.component
                .installed()?
                .ok_or_else(|| anyhow::anyhow!("Client no longer installed"))?,
            package,
            &tag,
            trigger,
        )?;
        {
            let mut state = self.state.lock().unwrap();
            if !self.ready(&state, 0)
                || state.handoff(false).is_none()
                || state.status.version.as_ref() != Some(&tag)
                || state.trigger() != trigger
            {
                return Ok(());
            }
            state.helper = Some(work.path().canonicalize()?);
        }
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

    fn authorize(&self, work: &std::path::Path) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.helper.as_deref() != Some(work) {
            return false;
        }
        let mut clients = self.clients.lock().unwrap();
        if !clients.ready(self.component, state.requested, 1, Instant::now())
            || state.handoff(false).is_none()
        {
            state.helper = None;
            return false;
        }
        if !state
            .status
            .version
            .as_deref()
            .is_some_and(|tag| release::record_attempt(self.component, tag).is_ok())
        {
            return false;
        }
        state.helper = None;
        clients.reserved = true;
        true
    }

    fn scheduled(self: &Arc<Self>) {
        self.begin(&mut self.state.lock().unwrap(), Action::Check, true);
    }

    #[cfg(test)]
    fn request(self: &Arc<Self>, action: Action) -> Status {
        self.begin(&mut self.state.lock().unwrap(), action, false)
    }

    fn begin(self: &Arc<Self>, state: &mut State, action: Action, scheduled: bool) -> Status {
        if action == Action::Reopen {
            let status = state.snapshot(self.component);
            if status.restart_desktop && !state.reopen {
                state.reopen = true;
                // A desktop may have opened after the helper's plan was written.
                state.helper = None;
            }
            return status;
        }
        if action == Action::Status || state.disabled {
            return state.snapshot(self.component);
        }
        if action == Action::Stage && !state.requested {
            state.requested = true;
            state.helper = None;
        }
        if state.status.busy() || state.staged.is_some() {
            return state.snapshot(self.component);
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
        state.snapshot(self.component)
    }

    fn check(&self, scheduled: bool) {
        let result = self.source.latest(self.component);
        let mut state = self.state.lock().unwrap();
        match result {
            Ok(Some(release)) => {
                state.status.version = Some(release.tag_name.clone());
                state.status.notes = release.body;
                state.status.phase = Phase::Available;
                if !state.requested && self.source.attempted(self.component, &release.tag_name) {
                    state.status.phase = Phase::Failed;
                    state.status.error = Some(format!(
                        "Fleetop {} could not be installed. Retry the update manually.",
                        release.tag_name
                    ));
                    return;
                }
                if state.requested
                    || (scheduled && state.mode == UpdateMode::Automatic && self.source.automatic())
                {
                    state.downloading();
                    drop(state);
                    self.download(release.tag_name);
                }
            }
            Ok(None) => {
                state.status.phase = Phase::Current;
                state.requested = false;
            }
            Err(error) => state.fail(error, "Could not check for updates. Try again later."),
        }
    }

    fn download(&self, tag: String) {
        let result = self
            .source
            .download(self.component, &tag, &|received, total| {
                let mut state = self.state.lock().unwrap();
                state.status.received = received;
                state.status.total = total;
            });
        let mut state = self.state.lock().unwrap();
        match result {
            Ok(package) => {
                state.status.total = Some(state.status.received);
                state.status.package = Some(package.name.clone());
                state.staged = Some(package);
                self.clients.lock().unwrap().staged(Instant::now());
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
    fn trigger(&self) -> install::Trigger {
        if self.reopen {
            install::Trigger::Reopen
        } else if self.requested {
            install::Trigger::Manual
        } else {
            install::Trigger::Automatic
        }
    }

    // The installer must recheck eligibility at the point of handoff, not when
    // a scheduled check or a potentially long download began.
    fn handoff(&self, foreground: bool) -> Option<&release::Verified> {
        if self.requested || (!foreground && self.mode == UpdateMode::Automatic) {
            self.staged.as_ref()
        } else {
            None
        }
    }

    fn snapshot(&self, component: Component) -> Status {
        let mut status = self.status.clone();
        status.requested = self.handoff(true).is_some();
        status.mode = self.mode;
        status.restart_desktop = status.requested && component == Component::Gui;
        status.waiting_for_background = self.handoff(false).is_some() && !status.requested;
        status
    }

    fn downloading(&mut self) {
        self.status.phase = Phase::Downloading;
        self.status.error = None;
        self.status.received = 0;
        self.status.total = None;
    }

    fn fail(&mut self, error: anyhow::Error, fallback: &'static str) {
        self.requested = false;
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
