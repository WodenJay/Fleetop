mod handoff;
mod helper;
#[cfg(unix)]
mod swap;
use super::Verified;
#[cfg(any(not(windows), test))]
use anyhow::ensure;
use anyhow::{Context, Result, bail};
pub use handoff::{Resume, restart_dir, window_opened};
use helper::Prepared;
#[cfg(unix)]
pub use helper::run_helper;
use std::{
    fs,
    io::Seek,
    path::{Path, PathBuf},
    process::Command,
};

#[cfg(windows)]
fn stage(package: fs::File, dir: &Path) -> Result<PathBuf> {
    let path = dir.join("fleetop.exe");
    let mut archive = zip::ZipArchive::new(std::io::BufReader::new(package))?;
    std::io::copy(
        &mut archive.by_name("fleetop.exe")?,
        &mut fs::File::create(&path)?,
    )?;
    Ok(path)
}

#[cfg(target_os = "macos")]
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

#[cfg(not(any(windows, target_os = "macos")))]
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
                && exe.ends_with("Contents/MacOS/fleetop"),
            "Not running from an app bundle"
        );
        Ok(bundle.to_owned())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let appdir = std::env::var_os("APPDIR").context("Not running from an AppImage")?;
        ensure!(exe.starts_with(appdir), "Not running from an AppImage");
        Ok(fs::canonicalize(
            std::env::var_os("APPIMAGE").context("Missing AppImage path")?,
        )?)
    }
}

#[cfg(any(unix, test))]
fn command(path: &Path) -> Command {
    if cfg!(target_os = "macos") {
        Command::new(path.join("Contents/MacOS/fleetop"))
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

const NOT_WRITABLE: &str = "Cannot write to the installation directory. Install manually";

#[cfg(windows)]
fn staging(target: &Path) -> Result<PathBuf> {
    // A running executable reports a sharing violation, unless access is denied anyway.
    if let Err(err) = fs::OpenOptions::new().write(true).open(target)
        && err.kind() == std::io::ErrorKind::PermissionDenied
    {
        return Err(err).context(NOT_WRITABLE);
    }
    // Not beside the target: on the desktop, the directory would show up as an icon.
    let dir = crate::instance::directory();
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Swapping the applications needs both on one file system.
#[cfg(unix)]
fn staging(target: &Path) -> Result<PathBuf> {
    Ok(target.parent().context("Invalid install path")?.to_owned())
}

/// Does everything that can be done while Fleetop still runs.
pub fn prepare(package: &Verified, resume: &Resume) -> Result<Prepared> {
    let target = destination()?;
    let work = tempfile::Builder::new()
        .prefix(".fleetop-")
        .tempdir_in(staging(&target)?)
        .context(NOT_WRITABLE)?;
    // The clone shares its position with a package that an earlier attempt has read.
    let mut file = package.0.try_clone()?;
    file.rewind()?;
    stage(file, work.path())?;
    Prepared::start(&target, work, resume)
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
            if !super::super::DISTRIBUTION {
                assert!(super::super::download("v1.0.0", |_, _| {}).is_err());
            }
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
