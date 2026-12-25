use super::*;
use crate::support::Fleet;
#[cfg(windows)]
use std::io::Write;

#[test]
fn packaged_resident_recovers_alerts_after_upgrade_and_rollback() -> Result<()> {
    for full in [false, true] {
        let Some(path) = std::env::var_os(if full {
            "FLEETOP_TEST_FULL"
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
        let set = Installation::package(full);
        set.stage(fs::File::open(&path)?, bin)?;
        #[cfg(windows)]
        for name in set.names() {
            fs::OpenOptions::new()
                .append(true)
                .open(bin.join(name))?
                .write_all(b"previous")?;
        }
        set.check(bin, crate::VERSION)?;
        fleet.configure("Host train eval test", r#"{"alert_sound":"glass"}"#);
        let mut cmd = set.command(&set.resident(bin));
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
        let messages = || fs::read_to_string(home.join("notifications")).unwrap_or_default();
        let arm = |alias: &str| -> Result<()> {
            connect()?.set_alert(alias, true)?;
            fleet.sample(alias, 1024);
            fleet.wait_for(&format!("{alias}-1024"));
            Ok(())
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
            let verified = super::super::release::signed_fixture(Path::new(&path), full)?;
            set.stage(verified.file, work.path())?;
            set.check(work.path(), crate::VERSION)?;
            #[cfg(unix)]
            let original = std::os::unix::fs::MetadataExt::ino(&bin.join(set.name()).metadata()?);
            #[cfg(windows)]
            for name in set.names() {
                if reject {
                    fs::OpenOptions::new()
                        .append(true)
                        .open(work.path().join(name))?
                        .write_all(b"rejected")?;
                }
            }
            // Startup verification may outlast the freshness window. Hold the
            // first post-restart sample until the final resident is ready.
            fs::remove_file(home.join(format!("{alias}.sample")))?;
            fs::remove_file(home.join(format!("{alias}-1024")))?;
            // On an interactive Windows station, reject a version-correct GUI
            // after resident readiness, not merely a mismatched resident.
            #[cfg(windows)]
            let reject_gui = reject && full && daemon::tray::desktop_available();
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
            let mut command = set.helper(work.path(), &set.resident(bin), version)?;
            let mut helper = Owned(
                command
                    .env("FLEETOP_HOME", home)
                    .env("FLEETOP_TEST_FENCED", "1")
                    .spawn()?,
            );
            let result = helper.0.wait()?;
            assert_eq!(result.success(), !reject);
            assert!(!work.path().exists());
            #[cfg(unix)]
            assert_eq!(
                std::os::unix::fs::MetadataExt::ino(&bin.join(set.name()).metadata()?) == original,
                reject
            );
            #[cfg(windows)]
            for name in set.names() {
                let data = fs::read(bin.join(name))?;
                assert!(!data.ends_with(b"previous") && !data.ends_with(b"rejected"));
            }
            if !full {
                assert_eq!(fs::read_dir(bin)?.count(), 1);
            }
            let next = connect()?.info()?;
            assert_ne!(pid, next.pid);
            pid = next.pid;
            if reject_gui {
                set.verify(bin, crate::VERSION, true)?;
            }
            if reject {
                let status = connect()?.update(super::super::Action::Status)?;
                assert!(status.error.unwrap().contains("restored"));
            }
            fleet.sample(alias, 1024);
            fleet.wait_for(&format!("{alias}-1024"));
            assert_eq!(connect()?.dashboard().next_frame()?.alerts, before);
            assert_eq!(messages(), expected);
            fleet.sample(alias, 2048);
            expected.push_str(&format!("{alias} Glass\n"));
            wait(|| messages() == expected).context("post-update confirmation")?;
            assert!(!home.join(format!("{alias}.overlap")).exists());
        }
        assert!(old.0.wait()?.success());
        #[cfg(windows)]
        if full {
            let work = tempfile::Builder::new()
                .prefix(".fleetop-")
                .tempdir_in(bin)?;
            set.stage(fs::File::open(&path)?, work.path())?;
            fs::OpenOptions::new()
                .append(true)
                .open(set.resident(work.path()))?
                .write_all(b"changed")?;
            fs::remove_file(work.path().join("fleetop-gui.exe"))?;
            let size = set.resident(bin).metadata()?.len();
            let mut command = set.helper(work.path(), &set.resident(bin), crate::VERSION)?;
            let mut helper = Owned(
                command
                    .env("FLEETOP_HOME", home)
                    .env("FLEETOP_TEST_FENCED", "1")
                    .spawn()?,
            );
            assert!(!helper.0.wait()?.success());
            assert!(!work.path().exists());
            assert_eq!(set.resident(bin).metadata()?.len(), size);
            assert_ne!(pid, connect()?.info()?.pid);
            assert_eq!(messages(), expected);
        }
        connect()?.shutdown()?;
    }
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
    Installation::package(false).verify(bin, crate::VERSION, true)?;
    let full = Installation::package(true);
    full.verify(bin, crate::VERSION, false)?;
    assert!(full.verify(bin, crate::VERSION, true).is_err());
    Ok(())
}

#[cfg(windows)]
#[test]
fn missing_second_component_restores_the_first() -> Result<()> {
    let fleet = Fleet::new();
    let bin = fleet.0.path();
    let work = tempfile::tempdir_in(bin)?;
    fs::write(bin.join("fleetop.exe"), "old cli")?;
    fs::write(bin.join("fleetop-gui.exe"), "old gui")?;
    fs::write(work.path().join("fleetop.exe"), "new cli")?;
    let set = Installation::Windows { full: true };
    assert!(
        set.replace(work.path(), || panic!("incomplete release launched"))
            .is_err()
    );
    assert_eq!(fs::read(bin.join("fleetop.exe"))?, b"old cli");
    assert_eq!(fs::read(bin.join("fleetop-gui.exe"))?, b"old gui");
    Ok(())
}
