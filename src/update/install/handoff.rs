use std::{fs, path::PathBuf, thread, time::Duration};
#[cfg(unix)]
use std::{io, path::Path, time::Instant};

const HANDOFF: &str = "FLEETOP_RESTART_DIR";

pub fn restart_dir() -> Option<PathBuf> {
    let name = std::env::var(HANDOFF).ok()?;
    if !name.starts_with(".fleetop-")
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'-')
    {
        return None;
    }
    let work = super::destination().ok()?.with_file_name(name);
    work.is_dir().then_some(work)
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
