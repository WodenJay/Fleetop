use crate::daemon::{self, Component, installation::Installed};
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
    installed: Vec<Installed>,
    packages: Vec<super::release::Verified>,
    tag: &str,
    reopen: bool,
) -> Result<Option<(Vec<tempfile::TempDir>, Command)>> {
    use std::io::Seek;
    ensure!(!installed.is_empty(), "No installations remaining");
    if !installed
        .iter()
        .map(|c| super::release::filename(tag, c.component))
        .eq(packages.iter().map(|p| &p.name).cloned())
    {
        return Ok(None);
    }
    let version = tag.strip_prefix('v').context("Invalid release tag")?;
    let mut dirs = Vec::new();
    let mut targets = Vec::new();
    for (client, mut package) in installed.into_iter().zip(packages) {
        ensure!(
            semver::Version::parse(&client.version)? <= semver::Version::parse(version)?,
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
        targets.push(Staged {
            client,
            work: work.path().to_owned(),
        });
        dirs.push(work);
    }
    Ok(Some((dirs, helper::command(&targets, version, reopen)?)))
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Staged {
    client: Installed,
    work: PathBuf,
}

// Each package stays on the destination's filesystem. Unwind replacements in
// reverse order if any later swap or the final startup check fails.
fn replace(targets: &[Staged], launch: impl FnOnce() -> Result<()>) -> Result<()> {
    let Some((first, rest)) = targets.split_first() else {
        return launch();
    };
    let target = first.client.destination()?;
    let next = first
        .work
        .join(target.file_name().context("Missing filename")?);
    #[cfg(unix)]
    {
        swap::exchange(target, &next)?;
        let result = replace(rest, launch);
        if result.is_err() {
            swap::exchange(target, &next).context("Cannot restore original installation")?;
        }
        result
    }
    #[cfg(windows)]
    {
        let backup = first.work.join("previous");
        if first.client.component == Component::Cli {
            // Windows allows renaming a mapped image, but not overwriting it.
            // The CLI is always first, so the outer helper owns its cleanup.
            retry(|| fs::rename(target, &backup))?;
            let result = retry(|| fs::rename(&next, target))
                .map_err(anyhow::Error::from)
                .and_then(|_| replace(rest, launch));
            if result.is_err() {
                retry(|| fs::rename(&backup, target)).context("Could not restore CLI")?;
            } else if fs::remove_file(&backup).is_err() {
                fs::rename(backup, first.work.join("retired"))?;
            }
            return result;
        }
        fs::copy(target, &backup)?;
        // Reuse the original file so Explorer keeps its desktop position.
        retry(|| fs::OpenOptions::new().write(true).open(target))?;
        let result = retry(|| fs::copy(&next, target))
            .map_err(anyhow::Error::from)
            .and_then(|_| replace(rest, launch));
        if result.is_err() {
            retry(|| fs::copy(&backup, target)).context("Could not restore backup")?;
        }
        fs::remove_file(backup).ok();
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
