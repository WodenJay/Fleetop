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
            // The AppImage runtime may have forked the resident.
            // SAFETY: only signal the child's group if its PID is the group ID.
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

pub(super) fn command(targets: &[Staged], version: &str, reopen: bool) -> Result<Command> {
    let first = targets.first().context("No packages to install")?;
    let work = &first.work;
    let source = &first.client.path;
    serde_json::to_writer(
        fs::File::create_new(work.join("plan"))?,
        &(targets, version, reopen),
    )?;
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let helper = work.join(".fleetop-installer.exe");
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
        let mut cmd = first.client.command(source);
        cmd.arg("--fleetop-install").arg(work);
        cmd
    };
    cmd.stdin(Stdio::null()).stdout(Stdio::null());
    Ok(cmd)
}

// Keep both backups until the actual restored window acknowledges startup.
fn reopen_desktop(targets: &[Staged]) -> Result<()> {
    let desktop = targets
        .iter()
        .find(|target| target.client.component == Component::Gui)
        .context("Missing desktop installation")?;
    let client = &desktop.client;
    let ready = desktop.work.join("ready");
    let mut cmd = client.command(&client.path);
    cmd.env("FLEETOP_RESTART_DIR", desktop.work.file_name().unwrap())
        .env(
            "FLEETOP_RESUME",
            serde_json::json!({"previous_version": client.version}).to_string(),
        )
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    if let Some(root) = daemon::home() {
        cmd.current_dir(root).args(["--ui-smoke", "--package"]);
    }
    let mut gui = Owned(cmd.spawn()?);
    wait(|| ready.is_file() || !matches!(gui.0.try_wait(), Ok(None)))?;
    ensure!(gui.0.try_wait()?.is_none(), "Desktop exited during startup");
    fs::remove_file(ready).context("Desktop did not confirm startup")?;
    if daemon::home().is_some() {
        wait(|| !matches!(gui.0.try_wait(), Ok(None)))?;
    } else {
        std::mem::forget(gui);
    }
    Ok(())
}

fn launch(targets: &[Staged], version: &str, rollback: bool, reopen: bool) -> Result<()> {
    let first = &targets[0].client;
    let mut cmd = first.command(&first.path);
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
        targets.iter().try_for_each(|item| {
            let client = &item.client;
            let expected = if rollback { &client.version } else { version };
            client.verify(
                item.work.parent().context("Missing directory")?,
                expected,
                !rollback && daemon::tray::desktop_available(),
            )
        })
    }
    .and_then(|()| {
        if reopen {
            reopen_desktop(targets)
        } else {
            Ok(())
        }
    });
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

pub(crate) fn run() -> Result<()> {
    #[cfg(windows)]
    let work = env::current_exe()?.parent().unwrap().to_owned();
    #[cfg(unix)]
    let work =
        PathBuf::from(env::args_os().nth(2).context("Missing staged update")?).canonicalize()?;
    let (targets, version, reopen): (Vec<Staged>, String, bool) =
        serde_json::from_reader(fs::File::open(work.join("plan"))?)?;
    let first = targets.first().context("Empty installation")?;
    ensure!(
        first.work.canonicalize()? == work.canonicalize()?,
        "Invalid staging directory"
    );
    for item in &targets {
        ensure!(
            item.work.parent() == item.client.destination()?.parent()
                && item
                    .work
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.starts_with(".fleetop-")),
            "Invalid destination"
        );
        if let Some(root) = daemon::home() {
            ensure!(
                item.work
                    .canonicalize()?
                    .starts_with(root.canonicalize()?.join("test-install")),
                "Invalid test destination"
            );
        } else {
            ensure!(
                item.client.component.installed()?.as_ref() == Some(&item.client),
                "Installation changed"
            );
        }
    }
    let _fixture = daemon::fixture_guard()?;
    let lock = daemon::startup_lock()?;
    let client = daemon::Client::connect()?.context("No active resident")?;
    client.finish(daemon::Request::Install(work.canonicalize()?))?;
    let result = replace(&targets, || {
        // The new resident resolves the GUI when it registers the desktop shortcut.
        for item in &targets {
            let mut updated = item.client.clone();
            updated.version.clone_from(&version);
            updated.save()?;
        }
        launch(&targets, &version, false, reopen)
    });
    if result.is_err() {
        // Retain backups and never start a mixed installation if restoration failed.
        for item in &targets {
            item.client
                .check(item.work.parent().unwrap(), &item.client.version)?;
            item.client.save()?;
        }
        launch(&targets, &first.client.version, true, false)?;
    }
    drop(lock);
    let desktop = (reopen && result.is_err()).then(daemon::tray::show);
    for item in &targets {
        #[cfg(unix)]
        fs::remove_dir_all(&item.work)?;
        #[cfg(windows)]
        {
            let name = item
                .client
                .destination()?
                .file_name()
                .context("Missing filename")?;
            let _ = fs::remove_file(item.work.join(name));
            if item.work == first.work {
                fs::remove_file(item.work.join("plan"))?;
            } else {
                fs::remove_dir(&item.work)?;
            }
        }
    }
    desktop.transpose()?;
    result
}
