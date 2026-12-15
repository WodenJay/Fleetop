mod handoff;
mod swap;
use super::Verified;
#[cfg(any(not(windows), test))]
use anyhow::ensure;
use anyhow::{Context, Result, bail};
pub use handoff::{restart_dir, window_opened};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

#[cfg(windows)]
fn stage(bytes: &[u8], dir: &Path) -> Result<PathBuf> {
    let path = dir.join("fleetop.exe");
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
    std::io::copy(
        &mut archive.by_name("fleetop.exe")?,
        &mut fs::File::create(&path)?,
    )?;
    Ok(path)
}

#[cfg(target_os = "macos")]
fn stage(bytes: &[u8], dir: &Path) -> Result<PathBuf> {
    let zip = dir.join("update.zip");
    fs::write(&zip, bytes)?;
    ensure!(
        Command::new("/usr/bin/ditto")
            .args(["-x", "-k"])
            .arg(zip)
            .arg(dir)
            .status()?
            .success(),
        "Could not extract application"
    );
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
fn stage(bytes: &[u8], dir: &Path) -> Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("fleetop.AppImage");
    fs::write(&path, bytes)?;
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

pub fn restart(package: Verified) -> Result<()> {
    let target = destination()?;
    let work = tempfile::Builder::new()
        .prefix(".fleetop-")
        .tempdir_in(target.parent().context("Invalid install path")?)
        .context("Cannot write to the installation directory. Install manually")?;
    let next = stage(&package.0, work.path())?;
    replace(&target, &next, work, handoff::launch)
}

fn replace(
    target: &Path,
    next: &Path,
    work: tempfile::TempDir,
    launch: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> Result<()> {
    let backup = match swap::install(target, next) {
        Ok(backup) => backup,
        Err(err) => {
            // ReplaceFileW can fail after moving the original to the backup.
            #[cfg(windows)]
            if work.path().join("previous.exe").exists() {
                let dir = work.keep();
                bail!(
                    "Replacement failed: {err}. Original saved in {}",
                    dir.display()
                );
            }
            return Err(err).context("Cannot replace application. Install manually");
        }
    };
    if let Err(err) = launch(target, work.path()) {
        if let Err(rollback) = swap::restore(target, &backup) {
            let _ = work.keep();
            bail!(
                "Update failed: {err}. Could not restore ({rollback}); original saved at {}",
                backup.display()
            );
        }
        return Err(err.into());
    }
    Ok(())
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
        let bytes = fs::read(package)?;
        let target = stage(&bytes, dir.path())?;
        let work = tempfile::tempdir_in(dir.path())?;
        let next = stage(&bytes, work.path())?;
        replace(&target, &next, work, |path, _| {
            assert!(command(path).arg("--version").status()?.success());
            Ok(())
        })
    }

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
            assert!(
                replace(&target, &next, work, |_, _| Err(std::io::Error::other(
                    "launch"
                )))
                .is_err()
            );
            assert_eq!(fs::read_to_string(&target).unwrap(), "original");
        }
    }
}
