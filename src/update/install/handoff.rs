use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf, thread, time::Duration};
#[cfg(unix)]
use std::{io, path::Path, time::Instant};

const HANDOFF: &str = "FLEETOP_RESTART_DIR";

const RESUME: &str = "FLEETOP_RESUME";
pub(super) const ERROR: &str = "FLEETOP_UPDATE_ERROR";

/// What the app carries over an update restart, whether or not the update works out.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Resume {
    /// Start without opening the main window.
    pub background: bool,
    /// Servers with an armed GPU alert.
    pub alerts: Vec<String>,
    /// Why the update was rolled back.
    #[serde(skip)]
    pub error: Option<String>,
}

impl Resume {
    pub(super) fn pass_to(&self, helper: &mut std::process::Command) -> anyhow::Result<()> {
        helper.env(RESUME, serde_json::to_string(self)?);
        Ok(())
    }

    /// Call before any thread starts. Removes the variables, so that terminals
    /// opened from Fleetop do not inherit them.
    pub fn take() -> Self {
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
        resume
    }
}

pub fn restart_dir() -> Option<PathBuf> {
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

pub fn window_opened(work: PathBuf) {
    let Ok(_) = fs::File::create_new(work.join("ready")) else {
        return;
    };
    // v0.1.2 and earlier have no helper to remove the backup.
    #[cfg(windows)]
    if !work.join("waiting").exists() {
        thread::spawn(move || {
            let backup = work.join("previous.exe");
            while backup.is_file() {
                thread::sleep(Duration::from_millis(500));
                if !work.join("ready").exists() && fs::remove_file(&backup).is_ok() {
                    let _ = fs::remove_dir(&work);
                    break;
                }
            }
        });
    }
}

#[cfg(unix)]
pub(super) fn launch(path: &Path, work: &Path) -> io::Result<()> {
    use std::os::unix::process::CommandExt;
    let mut child = super::command(path)
        .process_group(0)
        .env(HANDOFF, work.file_name().unwrap())
        .spawn()?;
    let ready = work.join("ready");
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(45) {
        if let Some(status) = child.try_wait()? {
            return Err(io::Error::other(format!(
                "New app exited before opening a window: {status}"
            )));
        }
        if ready.exists() {
            let _ = fs::remove_file(ready);
            return Ok(());
        }
        thread::sleep(Duration::from_millis(100));
    }
    // The AppImage runtime can fork Fleetop. Stop both before rolling back.
    // SAFETY: this unreaped child leads its own process group.
    unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
    let _ = child.wait();
    Err(io::ErrorKind::TimedOut.into())
}
