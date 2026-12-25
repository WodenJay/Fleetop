use crate::daemon;
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::Duration,
};
mod helper;
mod package;
pub(crate) use helper::run;
#[cfg(test)]
use helper::{Owned, wait};
#[cfg(unix)]
mod swap;

#[cfg(test)]
mod tests;

pub(super) fn prepare(
    verified: super::release::Verified,
    tag: &str,
) -> Result<(tempfile::TempDir, Command)> {
    use std::io::Seek;
    let exe = std::env::current_exe()?;
    let full = daemon::gui_executable()?.is_file();
    ensure!(
        verified.name == super::release::filename(tag, full),
        "Installation changed during download"
    );
    #[cfg(windows)]
    let (set, target) = (Installation::package(full), exe);
    #[cfg(unix)]
    let (set, target) = if full {
        #[cfg(target_os = "linux")]
        let target = daemon::appimage(&exe)?.context("Not an AppImage")?;
        #[cfg(target_os = "macos")]
        let target = {
            let bundle = exe.ancestors().nth(3).context("Not an app bundle")?;
            ensure!(
                bundle.extension().is_some_and(|e| e == "app")
                    && exe.parent() == Some(bundle.join("Contents/MacOS").as_path()),
                "Not an app bundle"
            );
            bundle.to_owned()
        };
        (
            Installation::Desktop(
                target
                    .file_name()
                    .context("Missing application name")?
                    .into(),
            ),
            target,
        )
    } else {
        ensure!(
            exe.file_name().is_some_and(|n| n == "fleetop"),
            "Not a CLI installation"
        );
        (Installation::package(false), exe)
    };
    let bin = target.parent().context("Missing installation directory")?;
    let work = tempfile::Builder::new()
        .prefix(".fleetop-")
        .tempdir_in(bin)?;
    let mut file = verified.file;
    file.rewind()?;
    set.stage(file, work.path())?;
    let version = tag.strip_prefix('v').context("Invalid release tag")?;
    set.check(work.path(), version)?;
    let command = set.helper(work.path(), &set.resident(bin), version)?;
    Ok((work, command))
}

#[derive(serde::Serialize, serde::Deserialize)]
enum Installation {
    #[cfg(unix)]
    Cli,
    #[cfg(unix)]
    Desktop(PathBuf),
    #[cfg(windows)]
    Windows { full: bool },
}

#[cfg(unix)]
impl Installation {
    fn replace(&self, work: &Path, launch: impl FnOnce() -> Result<()>) -> Result<()> {
        let target = work.parent().unwrap().join(self.name());
        let staged = work.join(self.name());
        swap::exchange(&target, &staged)?;
        let result = launch();
        if result.is_err() {
            swap::exchange(&target, &staged).context("Cannot restore original installation")?;
        }
        result
    }
}

#[cfg(windows)]
impl Installation {
    fn names(&self) -> &'static [&'static str] {
        match self {
            Self::Windows { full: true } => &["fleetop.exe", "fleetop-gui.exe"],
            Self::Windows { full: false } => &["fleetop.exe"],
        }
    }

    fn replace(&self, work: &Path, launch: impl FnOnce() -> Result<()>) -> Result<()> {
        let bin = work.parent().context("Missing installation directory")?;
        let backup = work.join("previous");
        fs::create_dir(&backup)?;
        let mut changed = Vec::new();
        let result = (|| {
            for name in self.names() {
                let target = bin.join(name);
                let saved = backup.join(name);
                fs::copy(&target, &saved)?;
                // Keep the original file identity so Explorer keeps its desktop position.
                retry(|| fs::OpenOptions::new().write(true).open(&target))?;
                changed.push((saved, target.clone()));
                retry(|| fs::copy(work.join(name), &target))?;
            }
            launch()
        })();
        if result.is_err() {
            let mut restored = Ok(());
            for (saved, target) in changed.into_iter().rev() {
                // An unavailable companion must not prevent restoring the resident executable.
                if let Err(error) = retry(|| fs::copy(&saved, &target)) {
                    restored = Err(error);
                }
            }
            restored.context("Could not restore backup")?;
        }
        fs::remove_dir_all(backup).ok();
        result
    }
}

#[cfg(windows)]
fn retry<T>(mut op: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    for _ in 0..50 {
        match op() {
            Err(e) if matches!(e.raw_os_error(), Some(5 | 32 | 33 | 1224)) => {
                thread::sleep(Duration::from_millis(100))
            }
            result => return result,
        }
    }
    op()
}
