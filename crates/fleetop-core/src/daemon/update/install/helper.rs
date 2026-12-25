use super::super::history;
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

pub(super) fn command(target: &Staged, version: &str, trigger: Trigger) -> Result<Command> {
    let work = &target.work;
    // The running resident owns the plan format. The client being repaired
    // may not even understand this generation of the installer.
    #[cfg(not(test))]
    let source = env::current_exe()?;
    #[cfg(test)]
    let source = &target.client.path;
    serde_json::to_writer(
        fs::File::create_new(work.join("plan"))?,
        &(target, version, trigger),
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
        #[cfg(test)]
        let mut cmd = target.client.command(source);
        #[cfg(not(test))]
        let mut cmd = daemon::launch_command(source)?;
        cmd.arg("--fleetop-install").arg(work);
        cmd
    };
    cmd.stdin(Stdio::null()).stdout(Stdio::null());
    Ok(cmd)
}

// Keep the backup until the restored window acknowledges startup.
fn reopen_desktop(desktop: &Staged) -> Result<()> {
    ensure!(
        desktop.client.component == Component::Gui,
        "Missing desktop installation"
    );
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

fn launch(target: &Staged, version: &str, rollback: bool, reopen: bool) -> Result<()> {
    // A failed update of an older client must not roll back a newer resident.
    let previous = if rollback {
        Installed::newest_registered()
    } else {
        None
    };
    let resident = previous.as_ref().unwrap_or(&target.client);
    let expected = if rollback { &resident.version } else { version };
    let mut cmd = resident.command(&resident.path);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd.arg("--fleetop-resume")
        .arg(if rollback { "rollback" } else { "updated" })
        .arg(target.client.component.preference())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = Owned(cmd.spawn()?);
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let mut result = None;
        let _ = wait(|| {
            result = daemon::Client::connect_for_update()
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
    let result = if info.version != expected || child.0.try_wait()?.is_some() {
        Err(anyhow::anyhow!("Resident rejected update"))
    } else {
        target.client.verify(
            target.work.parent().context("Missing directory")?,
            version,
            !rollback && daemon::tray::desktop_available(),
        )
    }
    .and_then(|()| {
        if reopen {
            reopen_desktop(target)
        } else {
            Ok(())
        }
    });
    if result.is_err() {
        // A responsive but rejected release must drain SSH and its AppImage runtime first.
        if let Ok(Some(mut client)) = daemon::Client::connect_for_update()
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
    let (target, version, trigger): (Staged, String, Trigger) =
        serde_json::from_reader(fs::File::open(work.join("plan"))?)?;
    let reopen = trigger == Trigger::Reopen;
    let client = &target.client;
    ensure!(
        target.work.canonicalize()? == work.canonicalize()?
            && target.work.parent() == client.destination()?.parent()
            && target
                .work
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.starts_with(".fleetop-")),
        "Invalid destination"
    );
    let _fixture = daemon::fixture_guard()?;
    let lock = daemon::startup_lock()?;
    if let Some(root) = daemon::home() {
        ensure!(
            target
                .work
                .canonicalize()?
                .starts_with(root.canonicalize()?.join("test-install")),
            "Invalid test destination"
        );
    } else {
        ensure!(
            client.component.installed()?.as_ref() == Some(client),
            "Installation changed"
        );
    }
    let resident = daemon::Client::connect_for_update()?.context("No active resident")?;
    resident.finish(daemon::Request::Install(work.canonicalize()?))?;
    let result = replace(&target, || {
        let mut updated = client.clone();
        updated.version.clone_from(&version);
        updated.save()?;
        launch(&target, &version, false, reopen)
    });
    if result.is_err() {
        client.check(target.work.parent().unwrap(), &client.version)?;
        client.save()?;
        launch(&target, &client.version, true, false)?;
    } else if client.component == Component::Gui && !reopen {
        // A reopened desktop records its own update after the window is accepted.
        if let Err(err) = history::record(
            &history::path(),
            Some(client.version.clone()),
            &version,
            trigger == Trigger::Automatic,
        ) {
            eprintln!("Cannot save update history: {err}");
        }
    }
    drop(lock);
    let desktop = (reopen && result.is_err()).then(daemon::tray::show);
    #[cfg(unix)]
    fs::remove_dir_all(&target.work)?;
    #[cfg(windows)]
    {
        let name = client
            .destination()?
            .file_name()
            .context("Missing filename")?;
        let _ = fs::remove_file(target.work.join(name));
        fs::remove_file(target.work.join("plan"))?;
    }
    desktop.transpose()?;
    result
}
