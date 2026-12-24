mod handoff;
#[cfg(any(test, unix))]
mod helper;
#[cfg(unix)]
mod swap;
use anyhow::Result;
#[cfg(any(unix, test))]
use anyhow::{Context, ensure};
pub use handoff::Resume;
#[cfg(unix)]
use handoff::restart_dir;
#[cfg(unix)]
pub use helper::run_helper;
use std::path::PathBuf;
#[cfg(any(unix, test))]
use std::{fs, path::Path, process::Command};

#[cfg(all(test, windows))]
fn stage(package: fs::File, dir: &Path) -> Result<PathBuf> {
    let path = dir.join("fleetop-gui.exe");
    let mut archive = zip::ZipArchive::new(std::io::BufReader::new(package))?;
    std::io::copy(
        &mut archive.by_name("fleetop-gui.exe")?,
        &mut fs::File::create(&path)?,
    )?;
    Ok(path)
}

#[cfg(all(test, target_os = "macos"))]
fn stage(mut package: fs::File, dir: &Path) -> Result<PathBuf> {
    let zip = dir.join("update.zip");
    std::io::copy(&mut package, &mut fs::File::create(&zip)?)?;
    ensure!(
        Command::new("/usr/bin/ditto")
            .args(["-x", "-k"])
            .arg(&zip)
            .arg(dir)
            .status()?
            .success(),
        "Could not extract application"
    );
    fs::remove_file(zip)?;
    let path = dir.join("Fleetop.app");
    ensure!(
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict"])
            .arg(&path)
            .status()?
            .success(),
        "Invalid application bundle"
    );
    Ok(path)
}

#[cfg(all(test, target_os = "linux"))]
fn stage(mut package: fs::File, dir: &Path) -> Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("fleetop.AppImage");
    std::io::copy(&mut package, &mut fs::File::create(&path)?)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
    Ok(path)
}

fn destination() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    #[cfg(windows)]
    return Ok(exe);
    #[cfg(target_os = "macos")]
    {
        let bundle = exe
            .ancestors()
            .nth(3)
            .context("Not running from an app bundle")?;
        ensure!(
            bundle.extension().is_some_and(|s| s == "app")
                && exe.ends_with("Contents/MacOS/fleetop-gui"),
            "Not running from an app bundle"
        );
        Ok(bundle.to_owned())
    }
    #[cfg(target_os = "linux")]
    crate::appimage(&exe)?.context("Not running from an AppImage")
}

#[cfg(any(unix, test))]
fn command(path: &Path) -> Command {
    if cfg!(target_os = "macos") {
        Command::new(path.join("Contents/MacOS/fleetop-gui"))
    } else {
        let mut cmd = Command::new(path);
        cmd.env_remove("APPIMAGE")
            .env_remove("APPDIR")
            .env_remove("ARGV0");
        // The runtime consumes --appimage-extract-and-run before starting Fleetop.
        #[cfg(target_os = "linux")]
        cmd.env("APPIMAGE_EXTRACT_AND_RUN", "1");
        cmd
    }
}

#[cfg(unix)]
enum Installation {
    Updated,
    Original(std::io::Error),
}

#[cfg(unix)]
fn replace(
    target: &Path,
    next: &Path,
    work: &Path,
    launch: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> Result<Installation> {
    let result = match swap::exchange(target, next) {
        Ok(()) => {
            let result = launch(target, work);
            if result.is_err() {
                // Leave the original intact if rollback itself fails.
                swap::exchange(target, next).with_context(|| {
                    format!("Could not restore original saved at {}", next.display())
                })?;
            }
            result
        }
        Err(err) => Err(err),
    };
    // A cleanup error must never relaunch a successfully opened window.
    for _ in 0..20 {
        if next.is_dir() {
            let _ = fs::remove_dir_all(next);
        } else {
            let _ = fs::remove_file(next);
        }
        let _ = fs::remove_file(work.join("ready"));
        let _ = fs::remove_file(work.join("waiting"));
        if fs::remove_dir(work).is_ok() || !work.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    Ok(match result {
        Ok(()) => Installation::Updated,
        Err(err) => Installation::Original(err),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn installation_source_and_native_package() -> Result<()> {
        let Some(package) = std::env::var_os("FLEETOP_TEST_PACKAGE") else {
            return Ok(());
        };
        ensure!(super::super::DISTRIBUTION, "Expected a distribution build");
        let dir = tempfile::tempdir()?;
        let target = stage(fs::File::open(&package)?, dir.path())?;
        #[cfg(windows)]
        {
            ensure!(
                command(&target).arg("--version").status()?.success(),
                "Cannot run staged package"
            );
            Ok(())
        }
        #[cfg(unix)]
        {
            let work = tempfile::tempdir_in(dir.path())?;
            let next = stage(fs::File::open(&package)?, work.path())?;
            let outcome = replace(&target, &next, work.path(), |path, _| {
                assert!(command(path).arg("--version").status()?.success());
                Ok(())
            })?;
            assert!(matches!(outcome, Installation::Updated));
            Ok(())
        }
    }

    #[cfg(unix)]
    #[test]
    fn failed_replace_or_launch_restores_original() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("app");
        fs::write(&target, "original").unwrap();
        for present in [false, true] {
            let work = tempfile::tempdir_in(dir.path()).unwrap();
            let next = work.path().join("next");
            if present {
                fs::write(&next, "new").unwrap();
            }
            let outcome = replace(&target, &next, work.path(), |_, _| {
                Err(std::io::Error::other("launch"))
            })
            .unwrap();
            assert!(matches!(outcome, Installation::Original(_)));
            assert!(!work.path().exists());
            assert_eq!(fs::read_to_string(&target).unwrap(), "original");
        }
    }
}
