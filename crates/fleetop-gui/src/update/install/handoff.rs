use fleetop_core::daemon::update::Handoff;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const HANDOFF: &str = "FLEETOP_RESTART_DIR";

const RESUME: &str = "FLEETOP_RESUME";
pub(super) const ERROR: &str = "FLEETOP_UPDATE_ERROR";

/// What the app carries over an update restart, whether or not the update works out.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Resume {
    /// Start without opening the main window.
    pub background: bool,
    /// Missing when upgrading from a version that predates update history.
    pub previous_version: Option<String>,
    /// Why the update was rolled back.
    #[serde(skip)]
    pub error: Option<String>,
}

impl Resume {
    /// Call before any thread starts. Removes the variables, so that terminals
    /// opened from Fleetop do not inherit them.
    pub fn take() -> (Self, Option<Handoff>) {
        let take = |name: &str| {
            let value = std::env::var(name).ok();
            // SAFETY: `main` has not started another thread yet.
            unsafe { std::env::remove_var(name) };
            value
        };
        let mut resume: Self = take(RESUME)
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default();
        resume.error = take(ERROR);
        let handoff = restart_dir()
            .map(|work| Handoff::new(work, resume.previous_version.take(), resume.background));
        take(HANDOFF);
        (resume, handoff)
    }
}

pub(super) fn restart_dir() -> Option<PathBuf> {
    let name = std::env::var(HANDOFF).ok()?;
    if !name.starts_with(".fleetop-")
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'-')
    {
        return None;
    }
    let sibling = super::destination().ok()?.with_file_name(&name);
    // Windows versions after 0.6.7 stage updates in the data directory.
    let mut places = vec![sibling];
    if cfg!(windows) {
        places.push(crate::instance::directory().join(&name));
    }
    places.into_iter().find(|work| work.is_dir())
}
