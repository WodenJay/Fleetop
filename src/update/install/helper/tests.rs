use super::*;

#[cfg(windows)]
#[test]
fn helper_waits_for_exit_and_cleans_up_after_success_or_rollback() -> Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    let dir = tempfile::Builder::new()
        .prefix("Fleetop test ' ")
        .tempdir()?;
    let root = dir.path();
    let source = root.join("stub.rs");
    let stub = root.join("stub.exe");
    fs::write(
        &source,
        // The helper starts Fleetop through the shell, which gives a console app a window.
        r#"
        #![windows_subsystem = "windows"]
        use std::{env, fs, time::Duration};
        fn main() {
            if env::args().nth(1).is_some() {
                std::thread::sleep(Duration::from_secs(30));
            } else if let Ok(name) = env::var("FLEETOP_RESTART_DIR") {
                let dir = env::current_exe().unwrap().with_file_name(name);
                assert!(dir.join("previous.exe").is_file());
                if env::var_os("REJECT_UPDATE").is_some() { return; }
                fs::write(dir.join("ready"), "").unwrap();
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    "#,
    )?;
    assert!(
        crate::process::spawn(
            Command::new("rustc")
                .creation_flags(CREATE_NO_WINDOW)
                .arg(source)
                .arg("-o")
                .arg(&stub)
        )?
        .wait()?
        .success()
    );
    for rollback in [false, true] {
        let target = root.join("Fleetop test.exe");
        fs::copy(&stub, &target)?;
        let work = tempfile::Builder::new()
            .prefix(".fleetop-")
            .tempdir_in(root)?;
        let next = work.path().join("fleetop.exe");
        fs::copy(&stub, &next)?;
        fs::OpenOptions::new()
            .append(true)
            .open(&next)?
            .write_all(b"new")?;
        let mut old = crate::process::spawn(Command::new(&target).arg("old"))?;
        let mut cmd = command_for(&target, work.path(), &root.join("startup.lock"), old.id())?;
        if rollback {
            cmd.env("REJECT_UPDATE", "1");
        }
        let mut helper = start_waiting(cmd, work.path())?;
        assert!(old.try_wait()?.is_none());
        helper.stdin.take().unwrap().write_all(b"install\n")?;
        if rollback {
            old.kill()?;
        }
        old.wait()?;
        assert_eq!(helper.wait()?.success(), !rollback);
        assert_eq!(fs::read(&target)?.ends_with(b"new"), !rollback);
        assert!(!work.path().exists());
        thread::sleep(Duration::from_millis(550));
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn confirmed_window_removes_backup_and_work_dir() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir()?;
    let target = dir.path().join("Fleetop");
    let work = tempfile::Builder::new()
        .prefix(".fleetop-")
        .tempdir_in(dir.path())?;
    let next = work.path().join("new");
    fs::write(work.path().join("waiting"), "")?;
    let executable = if cfg!(target_os = "macos") {
        fs::create_dir(&target)?;
        fs::create_dir_all(next.join("Contents/MacOS"))?;
        next.join("Contents/MacOS/fleetop")
    } else {
        fs::write(&target, "old")?;
        next.clone()
    };
    fs::write(
        &executable,
        format!(
            "#!/bin/sh\ntouch '{}/'/\"$FLEETOP_RESTART_DIR\"/ready\nsleep 1\n",
            dir.path().display()
        ),
    )?;
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o755))?;
    let outcome = replace(&target, &next, work.path(), handoff::launch)?;
    assert!(matches!(outcome, Installation::Updated));
    assert!(target.exists());
    assert!(!work.path().exists());
    Ok(())
}
