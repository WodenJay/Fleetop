use super::*;
use std::{
    io::Write,
    process::{Child, Stdio},
    thread,
    time::{Duration, Instant},
};

#[cfg(windows)]
fn command_for(target: &Path, work: &Path, gate: &Path, parent: u32) -> Result<Command> {
    use std::os::windows::process::CommandExt;
    let root = std::env::var_os("SystemRoot").context("Missing SystemRoot")?;
    let mut cmd =
        Command::new(PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"));
    cmd.creation_flags(0x08000000) // CREATE_NO_WINDOW
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            include_str!("windows.ps1"),
        ])
        .env("FLEETOP_GATE", gate)
        .env("FLEETOP_TARGET", target)
        .env("FLEETOP_WORK", work)
        .env("FLEETOP_PARENT", parent.to_string());
    Ok(cmd)
}

/// A staged update whose helper waits for the word to install it.
pub struct Prepared {
    helper: Child,
    work: tempfile::TempDir,
}

impl Prepared {
    pub(super) fn start(target: &Path, work: tempfile::TempDir, resume: &Resume) -> Result<Self> {
        let mut cmd = helper_command(target, &work)?;
        resume.pass_to(&mut cmd)?;
        let helper = start_waiting(cmd, work.path())?;
        Ok(Self { helper, work })
    }

    /// The helper installs the update as soon as this process exits.
    pub fn commit(mut self) -> Result<()> {
        self.helper
            .stdin
            .take()
            .context("Update helper is gone")?
            .write_all(b"install\n")?;
        let _ = self.work.keep();
        #[cfg(unix)]
        let _ = thread::Builder::new().spawn(|| {
            thread::sleep(Duration::from_secs(5));
            // SAFETY: terminate only this old process if graceful shutdown stalled.
            unsafe { libc::_exit(0) }
        });
        Ok(())
    }

    /// Blocks until the helper has let go of the staged update.
    pub fn cancel(mut self) {
        // `wait` closes the input first, which the helper takes as a no.
        let _ = self.helper.wait();
    }
}

fn helper_command(target: &Path, work: &tempfile::TempDir) -> Result<Command> {
    #[cfg(windows)]
    return command_for(
        target,
        work.path(),
        &crate::instance::directory().join("startup.lock"),
        std::process::id(),
    );
    #[cfg(unix)]
    {
        let mut cmd = Command::new(std::env::current_exe()?);
        cmd.arg("--install-update")
            .env("FLEETOP_RESTART_DIR", work.path().file_name().unwrap());
        // The helper resolves the installation while the AppImage is still mounted.
        ensure!(
            target.parent() == work.path().parent(),
            "Invalid update path"
        );
        Ok(cmd)
    }
}

fn start_waiting(mut cmd: Command, work: &Path) -> Result<Child> {
    cmd.stdin(Stdio::piped());
    #[cfg(windows)]
    let mut child = crate::process::spawn(&mut cmd)?;
    #[cfg(unix)]
    let mut child = cmd.spawn()?;
    let start = Instant::now();
    while !work.join("waiting").is_file() {
        if let Some(status) = child.try_wait()? {
            bail!("Update helper could not start: {status}");
        }
        if start.elapsed() >= Duration::from_secs(15) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Update helper timed out");
        }
        thread::sleep(Duration::from_millis(50));
    }
    Ok(child)
}

#[cfg(unix)]
pub fn run_helper() -> Result<()> {
    // SAFETY: getppid has no preconditions. Reparenting signals the old app's exit.
    let parent = unsafe { libc::getppid() };
    let target = destination()?;
    let work = restart_dir().context("Missing update directory")?;
    let instance = crate::instance::acquire(&crate::instance::directory(), true)?;
    fs::File::create_new(work.join("waiting"))?;
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    ensure!(line == "install\n", "Update cancelled");
    while unsafe { libc::getppid() } == parent {
        thread::sleep(Duration::from_millis(50));
    }
    let next = work.join(if cfg!(target_os = "macos") {
        "Fleetop.app"
    } else {
        "fleetop.AppImage"
    });
    match replace(&target, &next, &work, handoff::launch)? {
        Installation::Updated => Ok(()),
        Installation::Original(err) => {
            drop(instance);
            command(&target)
                .env_remove("FLEETOP_RESTART_DIR")
                .env(handoff::ERROR, err.to_string())
                .spawn()?;
            Err(err).context("Update failed; restarted original application")
        }
    }
}

#[cfg(test)]
mod tests;
