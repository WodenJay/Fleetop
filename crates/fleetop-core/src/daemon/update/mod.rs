mod release;
#[cfg(test)]
mod tests;

pub use release::{DISTRIBUTION, RELEASES};
use serde::{Deserialize, Serialize};
use std::{
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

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
    fn automatic(&self, tag: &str) -> bool;
    fn latest(&self) -> anyhow::Result<Option<release::Release>>;
    fn download(
        &self,
        tag: &str,
        progress: &dyn Fn(u64, Option<u64>),
    ) -> anyhow::Result<release::Verified>;
}

struct Github;
impl Source for Github {
    fn automatic(&self, tag: &str) -> bool {
        DISTRIBUTION && !release::attempted(tag)
    }
    fn latest(&self) -> anyhow::Result<Option<release::Release>> {
        release::check()
    }
    fn download(
        &self,
        tag: &str,
        progress: &dyn Fn(u64, Option<u64>),
    ) -> anyhow::Result<release::Verified> {
        release::download(tag, progress)
    }
}

#[derive(Default)]
struct State {
    staged: Option<release::Verified>,
    requested: bool,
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
        if super::home().is_some() {
            let mut state = updates.state.lock().unwrap();
            state.disabled = true;
            state.status = Status {
                phase: Phase::Failed,
                error: Some("Updates are disabled in an isolated session.".into()),
                ..Default::default()
            };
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
            && self.source.automatic(&tag)
        {
            state.downloading();
            let updates = self.clone();
            thread::spawn(move || updates.download(tag));
        }
    }

    fn scheduled(self: &Arc<Self>) {
        self.begin(Action::Check, true);
    }

    pub(super) fn request(self: &Arc<Self>, action: Action) -> Status {
        self.begin(action, false)
    }

    fn begin(self: &Arc<Self>, action: Action, scheduled: bool) -> Status {
        let mut state = self.state.lock().unwrap();
        if action == Action::Status || state.disabled {
            return state.snapshot();
        }
        if action == Action::Stage {
            state.requested = true;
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
                if state.requested
                    || (scheduled
                        && state.mode == UpdateMode::Automatic
                        && self.source.automatic(&release.tag_name))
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
        let result = self.source.download(&tag, &|received, total| {
            let mut state = self.state.lock().unwrap();
            state.status.received = received;
            state.status.total = total;
        });
        let mut state = self.state.lock().unwrap();
        match result {
            Ok(package) => {
                state.status.total = package.file.metadata().ok().map(|m| m.len());
                state.status.package = Some(package.name.clone());
                state.staged = Some(package);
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
    fn handoff(&self, foreground: bool) -> Option<&release::Verified> {
        if self.requested || (!foreground && self.mode == UpdateMode::Automatic) {
            self.staged.as_ref()
        } else {
            None
        }
    }

    fn snapshot(&self) -> Status {
        let mut status = self.status.clone();
        status.requested = self.handoff(true).is_some();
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
        self.status.phase = Phase::Failed;
        self.status.error = Some(release::failure_message(error, fallback));
    }
}
