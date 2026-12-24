use super::*;
use std::{
    env,
    process::{Child, Stdio},
    time::Instant,
};

pub(super) struct Owned(pub Child);
impl Drop for Owned {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            #[cfg(unix)]
            // The AppImage runtime may have forked the resident. Never signal our own group.
            unsafe {
                let pid = self.0.id() as libc::pid_t;
                if libc::getpgid(pid) == pid {
                    libc::kill(-pid, libc::SIGKILL);
                }
            }
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}

pub(super) fn wait(mut ready: impl FnMut() -> bool) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !ready() {
        ensure!(Instant::now() < deadline, "Update timed out");
        thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

impl Installation {
    pub(super) fn helper(&self, work: &Path, source: &Path, version: &str) -> Result<Command> {
        serde_json::to_writer(fs::File::create_new(work.join("plan"))?, &(self, version))?;
        #[cfg(windows)]
        let mut cmd = {
            use std::os::windows::process::CommandExt;
            let helper = work.join("installer.exe");
            fs::copy(source, &helper)?;
            let mut cmd = Command::new(
                PathBuf::from(env::var_os("SystemRoot").context("Missing SystemRoot")?)
                    .join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
            );
            cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
                .env("FLEETOP_HELPER", helper)
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    include_str!("helper.ps1"),
                ]);
            cmd
        };
        #[cfg(unix)]
        let mut cmd = {
            let mut cmd = self.command(source);
            cmd.arg("--fleetop-install").arg(work);
            cmd
        };
        cmd.stdin(Stdio::null()).stdout(Stdio::null());
        Ok(cmd)
    }

    fn launch(&self, bin: &Path, version: &str, rollback: bool) -> Result<()> {
        let mut cmd = self.command(&self.resident(bin));
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        cmd.arg("--fleetop-resume")
            .arg(if rollback { "rollback" } else { "updated" })
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut child = Owned(cmd.spawn()?);
        let (tx, rx) = std::sync::mpsc::channel();
        thread::spawn(move || {
            let mut result = None;
            let _ = wait(|| {
                result = daemon::Client::connect()
                    .ok()
                    .flatten()
                    .and_then(|mut client| client.info().ok());
                result.is_some()
            });
            let _ = tx.send(result);
        });
        let mut ready = None;
        wait(|| {
            ready = rx.try_recv().ok().flatten();
            ready.is_some() || !matches!(child.0.try_wait(), Ok(None))
        })?;
        let info = ready.context("Resident exited during startup")?;
        let result = if info.version != version || child.0.try_wait()?.is_some() {
            Err(anyhow::anyhow!("Resident rejected update"))
        } else {
            self.verify(bin, version, !rollback && daemon::tray::desktop_available())
        };
        if result.is_err() {
            // A responsive but rejected release must drain SSH and its AppImage runtime first.
            if let Ok(Some(mut client)) = daemon::Client::connect()
                && client.info().is_ok_and(|current| current.pid == info.pid)
                && client.finish(daemon::Request::Restart).is_ok()
            {
                wait(|| matches!(child.0.try_wait(), Ok(Some(_))))?;
            }
            return result;
        }
        // The resident is independent of this short-lived helper after acknowledgment.
        std::mem::forget(child);
        Ok(())
    }
}

pub(crate) fn run() -> Result<()> {
    #[cfg(windows)]
    let work = env::current_exe()?.parent().unwrap().to_owned();
    #[cfg(unix)]
    let work =
        PathBuf::from(env::args_os().nth(2).context("Missing staged update")?).canonicalize()?;
    let bin = work.parent().context("Missing installation directory")?;
    let name = work
        .file_name()
        .unwrap()
        .to_str()
        .context("Invalid update name")?;
    ensure!(name.starts_with(".fleetop-"), "Invalid staging directory");
    let (set, version): (Installation, String) =
        serde_json::from_reader(fs::File::open(work.join("plan"))?)?;
    #[cfg(unix)]
    ensure!(
        set.name().file_name() == Some(set.name().as_os_str()),
        "Invalid destination"
    );
    // Cover the entire gap between stopping the old resident and launching its replacement.
    let _fixture = daemon::fixture_guard()?;
    let _lock = daemon::startup_lock()?;
    let client = daemon::Client::connect()?.context("No active resident")?;
    client.finish(daemon::Request::Install(work.canonicalize()?))?;
    let result = set.replace(&work, || set.launch(bin, &version, false));
    if result.is_err() {
        // Never discard a retained backup or launch a mixed installation if restoration failed.
        set.check(bin, crate::VERSION)?;
        set.launch(bin, crate::VERSION, true)?;
    }
    #[cfg(unix)]
    fs::remove_dir_all(work)?;
    #[cfg(windows)]
    {
        for file in set.names() {
            let _ = fs::remove_file(work.join(file));
        }
        fs::remove_file(work.join("plan"))?;
    }
    result
}
