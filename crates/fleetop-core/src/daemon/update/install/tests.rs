use super::*;
use crate::support::Fleet;
#[cfg(windows)]
use std::io::Write;

fn installed(bin: &Path, gui: bool) -> Installed {
    let cli = format!("fleetop{}", std::env::consts::EXE_SUFFIX);
    let desktop = if cfg!(windows) {
        "fleetop-gui.exe"
    } else if cfg!(target_os = "macos") {
        "Fleetop.app/Contents/MacOS/fleetop-gui"
    } else {
        "Fleetop.AppImage"
    };
    Installed {
        path: bin.join(if gui { desktop } else { &cli }),
        component: if gui { Component::Gui } else { Component::Cli },
        version: crate::VERSION.into(),
    }
}

#[test]
fn packaged_resident_recovers_alerts_after_upgrade_and_rollback() -> Result<()> {
    for desktop in [false, true] {
        let Some(path) = std::env::var_os(if desktop {
            "FLEETOP_TEST_GUI"
        } else {
            "FLEETOP_TEST_CLI"
        }) else {
            continue;
        };
        let fleet = Fleet::new();
        let home = fleet.0.path();
        let target = home.join("test-install");
        fs::create_dir(&target)?;
        let bin = target.as_path();
        let set = installed(bin, desktop);
        set.stage(fs::File::open(&path)?, bin)?;
        #[cfg(windows)]
        fs::OpenOptions::new()
            .append(true)
            .open(&set.path)?
            .write_all(b"previous")?;
        set.check(bin, crate::VERSION)?;
        fleet.configure("Host train eval test", r#"{"alert_sound":"glass"}"#);
        let mut cmd = set.command(&set.path);
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        let mut old = Owned(
            cmd.env("FLEETOP_HOME", home)
                .env("FLEETOP_TEST_FENCED", "1")
                .arg("--fleetop-resident")
                .spawn()?,
        );
        let connect = || daemon::Client::connect_isolated(home)?.context("resident not restored");
        wait(|| connect().is_ok())?;
        let mut pid = connect()?.info()?.pid;
        let history = home.join("Fleetop/update-history.jsonl");
        fs::write(
            &history,
            r#"{"updated":1,"previous":null,"version":"0.8.0","automatic":false}"#,
        )?;
        let messages = || fs::read_to_string(home.join("notifications")).unwrap_or_default();
        let first_sample = |alias: &str| -> Result<()> {
            fleet.sample(alias, 1024);
            let mut client = connect()?;
            let mut feed = client.dashboard();
            wait(|| {
                feed.next_frame().is_ok_and(|frame| {
                    frame
                        .hosts
                        .iter()
                        .any(|h| h.alias == alias && h.ram.total_mib == Some(1024))
                })
            })
            .context("first alert sample")
        };
        let arm = |alias: &str| -> Result<()> {
            // Finish waking the stream before arming: cached samples cannot confirm an alert.
            let mut client = connect()?;
            fleet.sample(alias, 512);
            let status = client.status(&[alias.to_owned()])?;
            assert_eq!(status.servers[0].memory.total_mib, Some(512));
            client.set_alert(alias, true)?;
            drop(client);
            first_sample(alias)
        };
        arm("train")?;
        fleet.sample("train", 2048);
        fleet.wait_for("notifications");
        let mut expected = String::from("train Glass\n");
        for (alias, reject) in [("eval", false), ("test", true)] {
            arm(alias)?;
            let before = connect()?.dashboard().next_frame()?.alerts;
            assert!(before[0].triggered.is_some());
            assert!(before.last().unwrap().triggered.is_none());
            let work = tempfile::Builder::new()
                .prefix(".fleetop-")
                .tempdir_in(bin)?;
            let verified = super::super::release::signed_fixture(Path::new(&path), set.component)?;
            set.stage(verified.file, work.path())?;
            set.check(work.path(), crate::VERSION)?;
            #[cfg(unix)]
            let original = std::os::unix::fs::MetadataExt::ino(&set.destination()?.metadata()?);
            #[cfg(windows)]
            if reject {
                fs::OpenOptions::new()
                    .append(true)
                    .open(set.resident(work.path())?)?
                    .write_all(b"rejected")?;
            }
            // Startup verification may outlast the freshness window. Hold the
            // first post-restart sample until the final resident is ready.
            fs::remove_file(home.join(format!("{alias}.sample")))?;
            // On an interactive Windows station, reject a version-correct GUI
            // after resident readiness, not merely a mismatched resident.
            #[cfg(windows)]
            let reject_gui = reject && desktop && daemon::tray::desktop_available();
            #[cfg(unix)]
            let reject_gui = false;
            #[cfg(windows)]
            if reject_gui {
                version_stub(home, "fleetop-gui.exe")?;
                fs::copy(
                    home.join("fleetop-gui.exe"),
                    work.path().join("fleetop-gui.exe"),
                )?;
                set.check(work.path(), crate::VERSION)?;
            }
            let version = if reject && !reject_gui {
                "0.0.0"
            } else {
                crate::VERSION
            };
            let mut command = helper::command(
                &Staged {
                    client: set.clone(),
                    work: work.path().to_owned(),
                },
                version,
                if desktop && reject {
                    Trigger::Reopen
                } else {
                    Trigger::Automatic
                },
            )?;
            let mut helper = Owned(
                command
                    .env("FLEETOP_HOME", home)
                    .env("FLEETOP_TEST_FENCED", "1")
                    .spawn()?,
            );
            let result = helper.0.wait()?;
            assert_eq!(result.success(), !reject);
            assert_eq!(home.join("desktop.ready").exists(), desktop && reject);
            assert!(!work.path().exists());
            #[cfg(unix)]
            assert_eq!(
                std::os::unix::fs::MetadataExt::ino(&set.destination()?.metadata()?) == original,
                reject
            );
            #[cfg(windows)]
            {
                let data = fs::read(&set.path)?;
                assert!(!data.ends_with(b"previous") && !data.ends_with(b"rejected"));
            }
            assert_eq!(fs::read_dir(bin)?.count(), 1);
            let next = connect()?.info()?;
            assert_ne!(pid, next.pid);
            pid = next.pid;
            if reject_gui {
                set.verify(bin, crate::VERSION, true)?;
            }
            if reject {
                let status = connect()?.update(set.component, super::super::Action::Status)?;
                assert!(status.error.unwrap().contains("restored"));
            }
            first_sample(alias)?;
            assert_eq!(connect()?.dashboard().next_frame()?.alerts, before);
            assert_eq!(messages(), expected);
            fleet.sample(alias, 2048);
            expected.push_str(&format!("{alias} Glass\n"));
            wait(|| messages() == expected).context("post-update confirmation")?;
            assert!(!home.join(format!("{alias}.overlap")).exists());
        }
        assert!(old.0.wait()?.success());
        connect()?.shutdown()?;
        let entries = super::super::history::read(&history)?;
        assert_eq!(entries.len(), if desktop { 2 } else { 1 });
        assert_eq!(entries.last().unwrap().version, "0.8.0");
        if desktop {
            assert!(entries[0].automatic);
            assert_eq!(entries[0].previous.as_deref(), Some(set.version.as_str()));
            assert_eq!(entries[0].version, crate::VERSION);
        }
    }
    Ok(())
}

#[test]
fn updating_the_desktop_leaves_a_running_cli_watch_installed_and_connected() -> Result<()> {
    let (Some(cli), Some(gui)) = (
        std::env::var_os("FLEETOP_TEST_CLI"),
        std::env::var_os("FLEETOP_TEST_GUI"),
    ) else {
        return Ok(());
    };
    let fleet = Fleet::new();
    let home = fleet.0.path();
    fleet.configure("", "{}");
    let root = home.join("test-install");
    let mut clients = Vec::new();
    let mut package = None;
    for (dir, archive, desktop) in [("terminal", cli, false), ("my desktop", gui, true)] {
        let bin = root.join(dir);
        fs::create_dir_all(&bin)?;
        let client = installed(&bin, desktop);
        client.stage(fs::File::open(&archive)?, &bin)?;
        if desktop {
            package = Some(super::super::release::signed_fixture(
                Path::new(&archive),
                client.component,
            )?);
        }
        clients.push(client);
    }
    let mut resident = Owned(
        clients[0]
            .command(&clients[0].path)
            .env("FLEETOP_HOME", home)
            .env("FLEETOP_TEST_FENCED", "1")
            .arg("--fleetop-resident")
            .spawn()?,
    );
    let connect = || daemon::Client::connect_isolated(home)?.context("resident not restored");
    wait(|| connect().is_ok())?;

    // An unfiltered watch has no alias lease, but its connection becomes a
    // blocking client again as soon as the subscription ends.
    let mut reused = connect()?;
    let options = daemon::StatusOptions {
        watch: true,
        ..Default::default()
    };
    reused
        .subscribe(vec![])
        .with_options(options)
        .next_status()?;
    wait(|| reused.info().is_ok_and(|info| info.clients == 1))?;
    let denied = connect()?.finish(daemon::Request::Install(root.canonicalize()?));
    assert_eq!(denied.unwrap_err().to_string(), "Update handoff denied.");
    drop(reused);

    let frames = home.join("frames");
    let size = || frames.metadata().map_or(0, |meta| meta.len());
    let watch = Owned(
        clients[0]
            .command(&clients[0].path)
            .env("FLEETOP_HOME", home)
            .env("FLEETOP_TEST_FENCED", "1")
            .args(["status", "--watch", "--interval", "0.1", "--json"])
            .stdout(fs::File::create(&frames)?)
            .spawn()?,
    );
    wait(|| size() > 0).context("watch did not start")?;
    let cli_modified = clients[0].path.metadata()?.modified()?;
    let (work, mut command) = prepare(
        clients.pop().unwrap(),
        package.unwrap(),
        &format!("v{}", crate::VERSION),
        Trigger::Reopen,
    )?;
    let mut helper = Owned(
        command
            .env("FLEETOP_HOME", home)
            .env("FLEETOP_TEST_FENCED", "1")
            .spawn()?,
    );
    wait(|| !matches!(resident.0.try_wait(), Ok(None))).context("watch blocked installation")?;
    assert!(resident.0.wait()?.success());
    let before = size();
    wait(|| size() > before).context("watch did not reconnect")?;
    drop(watch);
    assert!(helper.0.wait()?.success());
    assert!(home.join("desktop.ready").exists());
    let entries = super::super::history::read(&home.join("Fleetop/update-history.jsonl"))?;
    assert_eq!(entries.len(), 1);
    assert!(!entries[0].automatic);
    assert!(!work.path().exists());
    assert_eq!(clients[0].path.metadata()?.modified()?, cli_modified);
    assert_eq!(connect()?.info()?.version, crate::VERSION);
    connect()?.shutdown()?;
    Ok(())
}

#[cfg(windows)]
fn version_stub(bin: &Path, name: &str) -> Result<()> {
    let source = bin.join("stub.rs");
    fs::write(
        &source,
        r#"#![windows_subsystem = "windows"]
fn main() { println!("{} {}", std::env::current_exe().unwrap().file_stem().unwrap().to_str().unwrap(), env!("STUB_VERSION")); }"#,
    )?;
    assert!(
        crate::support::command("rustc")
            .env("STUB_VERSION", crate::VERSION)
            .arg(source)
            .arg("-o")
            .arg(bin.join(name))
            .status()?
            .success()
    );
    Ok(())
}

#[cfg(windows)]
#[test]
fn version_only_gui_cannot_acknowledge_startup() -> Result<()> {
    let fleet = Fleet::new();
    let bin = fleet.0.path();
    version_stub(bin, "fleetop.exe")?;
    fs::copy(bin.join("fleetop.exe"), bin.join("fleetop-gui.exe"))?;
    installed(bin, false).verify(bin, crate::VERSION, true)?;
    let gui = installed(bin, true);
    gui.verify(bin, crate::VERSION, false)?;
    assert!(gui.verify(bin, crate::VERSION, true).is_err());
    Ok(())
}

#[cfg(windows)]
#[test]
fn replacing_the_cli_keeps_a_running_watch_alive() -> Result<()> {
    let dir = crate::support::Home::new();
    let cli = installed(dir.path(), false);
    let work = tempfile::tempdir_in(dir.path())?;
    let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
    fs::copy(system.join("System32/cmd.exe"), &cli.path)?;
    let mut watch = Owned(
        cli.command(&cli.path)
            .args(["/D", "/Q"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()?,
    );
    fs::write(cli.resident(work.path())?, b"new cli")?;
    let target = Staged {
        client: cli.clone(),
        work: work.path().to_owned(),
    };
    replace(&target, || Ok(()))?;
    assert_eq!(fs::read(cli.path)?, b"new cli");
    assert!(watch.0.try_wait()?.is_none());
    Ok(())
}

#[test]
fn failed_startup_restores_the_targeted_client() -> Result<()> {
    let fleet = Fleet::new();
    let terminal = tempfile::tempdir_in(fleet.0.path())?;
    let bin = terminal.path();
    let cli = installed(bin, false);
    let work = tempfile::tempdir_in(bin)?;
    fs::write(&cli.path, "old cli")?;
    fs::write(cli.resident(work.path())?, "new cli")?;
    let staged = Staged {
        client: cli.clone(),
        work: work.path().into(),
    };
    assert!(replace(&staged, || anyhow::bail!("startup failed")).is_err());
    assert_eq!(fs::read(cli.path)?, b"old cli");
    Ok(())
}
