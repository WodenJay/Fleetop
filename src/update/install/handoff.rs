use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    thread,
    time::Duration,
};
#[cfg(unix)]
use std::{io, time::Instant};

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
    pub fn handoff(&self) -> Option<Handoff> {
        Some(Handoff {
            work: restart_dir()?,
            previous: self.previous_version.clone(),
            automatic: self.background,
        })
    }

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
    pub fn window_opened(self, history: &Path) {
        let work = self.work;
        let Ok(_) = fs::File::create_new(work.join("ready")) else {
            return;
        };
        if let Err(err) = crate::update::history::record(history, self.previous, self.automatic) {
            eprintln!("Cannot save update history: {err}");
        }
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
    fn only_a_fresh_ready_signal_records_an_update() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let work = dir.path().join("work");
        let history = dir.path().join("history");
        let open = || {
            Handoff {
                work: work.clone(),
                previous: Some("0.6.7".into()),
                automatic: true,
            }
            .window_opened(&history)
        };

        open();
        assert!(!history.exists());
        fs::create_dir(&work)?;
        fs::write(work.join("waiting"), "")?;
        open();
        open();
        assert!(work.join("ready").exists());
        let entries = crate::update::history::read(&history)?;
        assert_eq!(entries.len(), 1);
        assert!(entries[0].automatic);
        assert_eq!(entries[0].previous.as_deref(), Some("0.6.7"));
        Ok(())
    }
}
