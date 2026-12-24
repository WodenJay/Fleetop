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
                let dir = env::current_exe().unwrap().with_file_name("data").join(name);
                assert!(dir.join("previous.exe").is_file());
                if env::var_os("REJECT_UPDATE").is_some() { return; }
                fs::write(dir.join("ready"), "").unwrap();
                std::thread::sleep(Duration::from_millis(500));
            } else if let Ok(error) = env::var("FLEETOP_UPDATE_ERROR") {
                fs::write(env::current_exe().unwrap().with_file_name("error"), error).unwrap();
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
    let data = root.join("data");
    fs::create_dir(&data)?;
    for rollback in [false, true] {
        let target = root.join("Fleetop test.exe");
        fs::copy(&stub, &target)?;
        // Explorer keeps an icon in place only while its file stays the same file.
        let same_file = root.join(format!("link {rollback}"));
        fs::hard_link(&target, &same_file)?;
        let work = tempfile::Builder::new()
            .prefix(".fleetop-")
            .tempdir_in(&data)?;
        let next = work.path().join("fleetop-gui.exe");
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
        assert!(fs::read(&same_file)? == fs::read(&target)?);
        assert!(!work.path().exists());
        thread::sleep(Duration::from_millis(550));
        assert_eq!(root.join("error").exists(), rollback);
    }
    let target = root.join("Fleetop test.exe");
    let before = fs::read(&target)?;
    let work = tempfile::tempdir_in(&data)?;
    let mut old = crate::process::spawn(Command::new(&target).arg("old"))?;
    let cmd = command_for(&target, work.path(), &root.join("startup.lock"), old.id())?;
    let helper = start_waiting(cmd, work.path())?;
    Prepared { helper, work }.cancel();
    old.kill()?;
    old.wait()?;
    assert!(fs::read(&target)? == before);
    assert!(fs::read_dir(&data)?.next().is_none());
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
        next.join("Contents/MacOS/fleetop-gui")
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
