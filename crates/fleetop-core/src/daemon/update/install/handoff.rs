use super::{super::history, Trigger, helper::wait};
use anyhow::{Context, Result, ensure};
#[cfg(windows)]
use std::thread;
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub(super) fn accept_window(
    work: &Path,
    mut running: impl FnMut() -> io::Result<bool>,
) -> Result<()> {
    let ready = work.join("ready");
    wait(|| ready.is_file() || !matches!(running(), Ok(true)))?;
    ensure!(running()?, "Desktop exited during startup");
    fs::remove_file(ready).context("Desktop did not confirm startup")
}

pub(super) fn record_if_closed(history: &Path, trigger: Trigger, previous: &str, version: &str) {
    // A reopened desktop records its own version after the helper accepts it.
    if trigger != Trigger::Reopen {
        record_best_effort(
            history,
            Some(previous.to_owned()),
            version,
            trigger == Trigger::Automatic,
        );
    }
}

fn record_best_effort(path: &Path, previous: Option<String>, version: &str, automatic: bool) {
    if let Err(err) = history::record(path, previous, version, automatic) {
        eprintln!("Cannot save update history: {err}");
    }
}

pub struct Handoff {
    work: PathBuf,
    previous: Option<String>,
    automatic: bool,
}

impl Handoff {
    pub fn new(work: PathBuf, previous: Option<String>, automatic: bool) -> Self {
        Self {
            work,
            previous,
            automatic,
        }
    }

    pub async fn window_opened(self, history: &Path, accepted: impl FnOnce()) {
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
        accepted();
        record_best_effort(history, self.previous, crate::VERSION, self.automatic);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_and_draft_cleanup_wait_for_the_helper_to_accept_the_window() -> Result<()> {
        use futures_lite::future::{block_on, poll_once};
        let dir = crate::support::Home::new();
        let work = dir.path();
        let history = work.join("history");
        let draft = work.join("update-session.json");
        fs::write(&draft, "unfinished")?;
        fs::write(work.join("waiting"), "")?;
        let open = || {
            Handoff::new(work.to_owned(), Some("0.6.7".into()), true)
                .window_opened(&history, || fs::remove_file(&draft).unwrap())
        };

        let mut opening = std::pin::pin!(open());
        assert!(block_on(poll_once(&mut opening)).is_none());
        assert!(work.join("ready").exists());
        block_on(open());
        assert!(!history.exists());
        assert_eq!(fs::read_to_string(&draft)?, "unfinished");

        assert!(accept_window(work, || Ok(false)).is_err());
        assert!(block_on(poll_once(&mut opening)).is_none());
        assert!(draft.exists());
        accept_window(work, || Ok(true))?;
        record_if_closed(&history, Trigger::Reopen, "0.6.7", crate::VERSION);
        block_on(opening);
        assert!(!draft.exists());
        let entries = history::read(&history)?;
        assert_eq!(entries.len(), 1);
        assert!(entries[0].automatic);
        assert_eq!(entries[0].previous.as_deref(), Some("0.6.7"));
        Ok(())
    }

    #[test]
    fn closed_desktop_records_each_accepted_upgrade_once() -> Result<()> {
        let dir = crate::support::Home::new();
        let path = dir.path().join("history");
        record_if_closed(&path, Trigger::Manual, "1.0.0", "1.0.1");
        record_if_closed(&path, Trigger::Automatic, "1.0.1", "1.0.2");
        let entries = history::read(&path)?;
        assert_eq!(entries.len(), 2);
        assert!(entries[0].automatic);
        assert_eq!(entries[0].previous.as_deref(), Some("1.0.1"));
        assert!(!entries[1].automatic);
        assert_eq!(entries[1].version, "1.0.1");
        Ok(())
    }
}
