use crate::daemon::{self, Component, installation::Installed};
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::Duration,
};
mod handoff;
pub use handoff::Handoff;
mod helper;
mod package;
pub(crate) use helper::run;
#[cfg(test)]
use helper::{Owned, wait};
#[cfg(unix)]
mod swap;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) enum Trigger {
    Automatic,
    Manual,
    Reopen,
}

pub(super) fn prepare(
    client: Installed,
    mut package: super::release::Verified,
    tag: &str,
    trigger: Trigger,
) -> Result<(tempfile::TempDir, Command)> {
    use std::io::Seek;
    ensure!(
        super::release::filename(tag, client.component) == package.name,
        "Wrong update package"
    );
    let version = tag.strip_prefix('v').context("Invalid release tag")?;
    let next = semver::Version::parse(version)?;
    ensure!(
        semver::Version::parse(&client.version)? <= next
            && semver::Version::parse(crate::VERSION)? <= next,
        "Cannot downgrade Fleetop"
    );
    let bin = client
        .destination()?
        .parent()
        .context("Missing installation directory")?;
    client.check(bin, &client.version)?;
    let work = tempfile::Builder::new()
        .prefix(".fleetop-")
        .tempdir_in(bin)?;
    package.file.rewind()?;
    client.stage(package.file, work.path())?;
    client.check(work.path(), version)?;
    let staged = Staged {
        client,
        work: work.path().to_owned(),
    };
    Ok((work, helper::command(&staged, version, trigger)?))
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Staged {
    client: Installed,
    work: PathBuf,
}

// Keep the original on the same filesystem until startup is acknowledged.
fn replace(staged: &Staged, launch: impl FnOnce() -> Result<()>) -> Result<()> {
    let target = staged.client.destination()?;
    let next = staged
        .work
        .join(target.file_name().context("Missing filename")?);
    #[cfg(unix)]
    {
        swap::exchange(target, &next)?;
        let result = launch();
        if result.is_err() {
            swap::exchange(target, &next).context("Cannot restore original installation")?;
        }
        result
    }
    #[cfg(windows)]
    {
        let backup = staged.work.join("previous");
        let cli = staged.client.component == Component::Cli;
        let installed = if cli {
            // Windows allows renaming a mapped image, but not overwriting it.
            retry(|| fs::rename(target, &backup))?;
            retry(|| fs::rename(&next, target))
        } else {
            // Reuse the original file so Explorer keeps its desktop position.
            fs::copy(target, &backup)?;
            retry(|| fs::OpenOptions::new().write(true).open(target))?;
            retry(|| fs::copy(&next, target)).map(drop)
        };
        let result = installed
            .map_err(anyhow::Error::from)
            .and_then(|_| launch());
        if result.is_err() {
            if cli {
                retry(|| fs::rename(&backup, target)).context("Could not restore CLI")?;
            } else {
                retry(|| fs::copy(&backup, target)).context("Could not restore backup")?;
            }
        }
        // Cleanup must not turn a live, acknowledged release into a rollback.
        if fs::remove_file(&backup).is_err() && cli && result.is_ok() {
            let _ = fs::rename(backup, staged.work.join("retired"));
        }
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
