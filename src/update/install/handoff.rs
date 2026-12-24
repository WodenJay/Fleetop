use serde::{Deserialize, Serialize};
#[cfg(unix)]
use std::io;
use std::{
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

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
    /// Servers with an armed GPU alert.
    pub alerts: Vec<String>,
    /// Why the update was rolled back.
    #[serde(skip)]
    pub error: Option<String>,
}

pub struct Handoff {
    work: PathBuf,
    previous: Option<String>,
    automatic: bool,
}

impl Resume {
    pub(super) fn pass_to(&self, helper: &mut std::process::Command) -> anyhow::Result<()> {
        helper.env(RESUME, serde_json::to_string(self)?);
        Ok(())
    }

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
        let handoff = restart_dir().map(|work| Handoff {
            work,
            previous: resume.previous_version.take(),
            automatic: resume.background,
        });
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

impl Handoff {
    pub async fn window_opened(self, history: &Path) {
        let work = self.work;
        let ready = work.join("ready");
        let Ok(_) = fs::File::create_new(&ready) else {
            return;
        };
        #[cfg(windows)]
        let legacy = !work.join("waiting").exists();
        // The helper may still roll back until it consumes the ready signal.
        // Allow for Windows retries while deleting the backup.
        let start = Instant::now();
        while !matches!(ready.try_exists(), Ok(false)) {
            if start.elapsed() >= Duration::from_secs(120) {
                return;
            }
            async_io::Timer::after(Duration::from_millis(50)).await;
        }
        if let Err(err) = crate::update::history::record(history, self.previous, self.automatic) {
            eprintln!("Cannot save update history: {err}");
        }
        // v0.1.2 and earlier have no helper to remove the backup.
        #[cfg(windows)]
        if legacy {
            thread::spawn(move || {
                let backup = work.join("previous.exe");
                while backup.is_file() {
                    thread::sleep(Duration::from_millis(500));
                    if fs::remove_file(&backup).is_ok() {
                        let _ = fs::remove_dir(&work);
                        break;
                    }
                }
            });
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_waits_for_the_helper_to_accept_the_new_window() -> std::io::Result<()> {
        use futures_lite::future::{block_on, poll_once};
        let dir = tempfile::tempdir()?;
        let work = dir.path();
        let history = work.join("history");
        fs::write(work.join("waiting"), "")?;
        let open = || {
            Handoff {
                work: work.to_owned(),
                previous: Some("0.6.7".into()),
                automatic: true,
            }
            .window_opened(&history)
        };

        let mut opening = std::pin::pin!(open());
        assert!(block_on(poll_once(&mut opening)).is_none());
        assert!(work.join("ready").exists());
        block_on(open());
        assert!(!history.exists());

        fs::remove_file(work.join("ready"))?;
        block_on(opening);
        let entries = crate::update::history::read(&history)?;
        assert_eq!(entries.len(), 1);
        assert!(entries[0].automatic);
        assert_eq!(entries[0].previous.as_deref(), Some("0.6.7"));
        Ok(())
    }
}
