use std::{
    fs, io,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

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
    // Only the new process can clean up the running Windows executable.
    #[cfg(windows)]
    thread::spawn(move || {
        for _ in 0..100 {
            thread::sleep(Duration::from_millis(100));
            if !work.join("ready").exists() && fs::remove_file(work.join("previous.exe")).is_ok() {
                let _ = fs::remove_dir(&work);
                break;
            }
        }
    });
}

pub(super) fn launch(path: &Path, work: &Path) -> io::Result<()> {
    let mut child = super::command(path)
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
    let _ = child.kill();
    let _ = child.wait();
    Err(io::ErrorKind::TimedOut.into())
}
