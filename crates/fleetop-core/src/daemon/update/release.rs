use crate::daemon::Component;
use anyhow::{Context, Result, ensure};
use reqwest::{StatusCode, blocking::Client};
use ring::{digest, signature};
use semver::Version;
use serde::Deserialize;
use std::{
    fs,
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub const RELEASES: &str = "https://github.com/WodenJay/Fleetop/releases";
pub const DISTRIBUTION: bool = option_env!("FLEETOP_DISTRIBUTION").is_some();
const API: &str = "https://api.github.com/repos/WodenJay/Fleetop/releases/latest";
const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Deserialize)]
pub struct Release {
    pub tag_name: String,
    pub body: Option<String>,
    draft: bool,
    prerelease: bool,
}

impl Release {
    fn newer(&self) -> bool {
        !self.draft
            && !self.prerelease
            && self
                .tag_name
                .strip_prefix('v')
                .and_then(|tag| Version::parse(tag).ok())
                .is_some_and(|v| {
                    v.pre.is_empty() && v.build.is_empty() && v > Version::parse(VERSION).unwrap()
                })
    }
}

fn client(timeout: u64) -> Result<Client> {
    Ok(Client::builder()
        .https_only(true)
        .user_agent(concat!("Fleetop/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(timeout))
        .build()?)
}

fn cache(name: &str) -> Option<PathBuf> {
    Some(dirs::cache_dir()?.join("Fleetop").join(name))
}

fn remember(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, text)
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// A little under a day. The hourly timer would otherwise just miss it, and wait
/// for the next hour.
const CHECK_INTERVAL: u64 = 24 * 60 * 60 - 10 * 60;

fn due_at(path: &Path, now: u64) -> bool {
    !fs::read_to_string(path)
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .is_some_and(|last| last <= now && now - last < CHECK_INTERVAL)
}

/// Whether the last successful check was a day ago.
pub fn due() -> bool {
    super::super::home().is_none() && cache("last-check").is_none_or(|path| due_at(&path, now()))
}

/// Whether installing `tag` was already tried. Still running an older version then
/// means that it failed.
pub fn attempted(tag: &str) -> bool {
    cache("attempted-update").is_some_and(|path| fs::read_to_string(path).is_ok_and(|t| t == tag))
}

// Only explicitly marked advice may reach the UI through an error chain.
#[derive(Debug)]
struct Advice(&'static str);

impl std::fmt::Display for Advice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

const UNVERIFIED: Advice = Advice("Could not verify the update. Nothing was installed.");

pub fn failure_message(error: anyhow::Error, fallback: &'static str) -> String {
    if let Some(e) = error.downcast_ref::<std::io::Error>()
        && e.kind() == std::io::ErrorKind::StorageFull
    {
        return "Not enough space for the update. Free up space and try again.".into();
    }
    error
        .downcast_ref::<Advice>()
        .map_or(fallback, |advice| advice.0)
        .into()
}

pub(super) fn alignment<'a>(
    running: &str,
    installed: impl IntoIterator<Item = &'a str>,
) -> Result<Option<String>> {
    let running = Version::parse(running)?;
    let mut newest = running.clone();
    let mut mixed = false;
    for version in installed {
        let version = Version::parse(version)?;
        ensure!(
            version.pre.is_empty() && version.build.is_empty(),
            "Not a stable release"
        );
        mixed |= version != running;
        newest = newest.max(version);
    }
    Ok(mixed.then(|| format!("v{newest}")))
}

pub(super) fn alignment_tag() -> Result<Option<String>> {
    let installed = super::super::installation::Installed::all()?;
    alignment(
        VERSION,
        installed.iter().map(|client| client.version.as_str()),
    )
}

pub fn check() -> Result<Option<Release>> {
    if super::super::home().is_some() {
        return Ok(None);
    }
    if DISTRIBUTION && let Some(tag_name) = alignment_tag()? {
        return Ok(Some(Release {
            tag_name,
            body: None,
            draft: false,
            prerelease: false,
        }));
    }
    let release = latest()?;
    // An unwritable cache must not disable checks.
    if let Some(path) = cache("last-check") {
        let _ = remember(&path, &now().to_string());
    }
    Ok(release)
}

fn latest() -> Result<Option<Release>> {
    let response = client(20)?.get(API).send()?;
    if response.status() == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let release: Release = serde_json::from_reader(response.error_for_status()?.take(2_000_000))?;
    Ok(release.newer().then_some(release))
}

pub(super) fn record_attempt(tag: &str) -> Result<()> {
    let path = cache("attempted-update").context("No update cache")?;
    remember(&path, tag)?;
    Ok(())
}

pub(super) fn filename(tag: &str, component: Component) -> String {
    let (name, ext) = match component {
        Component::Gui if cfg!(windows) => ("fleetop", "exe"),
        Component::Gui if cfg!(target_os = "linux") => ("fleetop", "AppImage"),
        Component::Gui => ("fleetop", "zip"),
        Component::Cli if cfg!(windows) => ("fleetop-cli", "zip"),
        Component::Cli => ("fleetop-cli", "tar.gz"),
    };
    format!(
        "{name}-{tag}-{}-{}.{ext}",
        std::env::consts::OS,
        std::env::consts::ARCH
    )
}

fn authenticate(key: &[u8], sums: &[u8], sig: &[u8], name: &str) -> Result<String> {
    signature::UnparsedPublicKey::new(&signature::ED25519, key)
        .verify(sums, sig)
        .map_err(|_| anyhow::anyhow!("Invalid update signature"))?;
    std::str::from_utf8(sums)?
        .lines()
        .find_map(|line| {
            let (hash, file) = line.split_once("  ")?;
            (file == name).then(|| hash.to_owned())
        })
        .context("No signed update for this version and platform")
}

/// The installer must read this open file, never reopen a path supplied by a client.
pub struct Verified {
    pub name: String,
    pub file: fs::File,
}

pub fn download(tag: &str, progress: impl Fn(u64, Option<u64>)) -> Result<Vec<Verified>> {
    if !DISTRIBUTION {
        return Err(anyhow::anyhow!("Cargo installation"))
            .context(Advice("Use Cargo to update this installation."));
    }
    ensure!(super::super::home().is_none(), "Isolated session");
    let installed = super::super::installation::Installed::all()?;
    ensure!(!installed.is_empty(), "No registered installations");
    let client = client(600)?;
    let get = |file: &str| {
        client
            .get(format!("{RELEASES}/download/{tag}/{file}"))
            .send()?
            .error_for_status()
    };
    let mut sums = Vec::new();
    let mut sig = Vec::new();
    get("SHA256SUMS")?.take(16384).read_to_end(&mut sums)?;
    get("SHA256SUMS.sig")?.take(65).read_to_end(&mut sig)?;
    let mut previous = 0;
    let count = installed.len();
    installed
        .into_iter()
        .enumerate()
        .map(|(i, client)| {
            let name = filename(tag, client.component);
            let package = verify(
                include_bytes!("public.key"),
                &sums,
                &sig,
                name,
                |name| {
                    let response = get(name)?;
                    let total = response.content_length();
                    Ok((response, total))
                },
                |bytes, total| {
                    progress(
                        previous + bytes,
                        total.filter(|_| i + 1 == count).map(|n| previous + n),
                    )
                },
            )?;
            previous += package.file.metadata()?.len();
            Ok(package)
        })
        .collect()
}

fn verify<R: Read>(
    key: &[u8],
    sums: &[u8],
    sig: &[u8],
    name: String,
    open: impl FnOnce(&str) -> Result<(R, Option<u64>)>,
    progress: impl Fn(u64, Option<u64>),
) -> Result<Verified> {
    let expected = authenticate(key, sums, sig, &name).context(UNVERIFIED)?;
    let (response, total) = open(&name)?;
    let file = receive_verified_package(response, &expected, total, progress)?;
    Ok(Verified { name, file })
}

fn receive_verified_package(
    mut response: impl Read,
    expected: &str,
    total: Option<u64>,
    progress: impl Fn(u64, Option<u64>),
) -> Result<fs::File> {
    // Keep the same anonymous file open through verification and staging.
    let mut package = tempfile::tempfile()?;
    let mut hash = digest::Context::new(&digest::SHA256);
    let mut received = 0;
    let mut buffer = [0; 65536];
    loop {
        let n = response.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        received += n as u64;
        ensure!(received <= 512 * 1024 * 1024, "Update too large");
        package.write_all(&buffer[..n])?;
        hash.update(&buffer[..n]);
        progress(received, total);
    }
    use std::fmt::Write as _;
    let mut actual = String::new();
    for byte in hash.finish().as_ref() {
        write!(actual, "{byte:02x}")?;
    }
    if expected != actual {
        return Err(anyhow::anyhow!("Downloaded update failed verification")).context(UNVERIFIED);
    }
    package.rewind()?;
    Ok(package)
}

#[cfg(test)]
pub(super) fn signed_fixture(path: &Path, component: Component) -> Result<Verified> {
    use signature::{Ed25519KeyPair, KeyPair};
    use std::fmt::Write as _;
    let key = Ed25519KeyPair::from_seed_unchecked(&[1; 32]).unwrap();
    let name = filename(&format!("v{VERSION}"), component);
    let mut hash = String::new();
    for byte in digest::digest(&digest::SHA256, &fs::read(path)?).as_ref() {
        write!(hash, "{byte:02x}")?;
    }
    let sums = format!("{hash}  {name}\n");
    verify(
        key.public_key().as_ref(),
        sums.as_bytes(),
        key.sign(sums.as_bytes()).as_ref(),
        name,
        |_| Ok((fs::File::open(path)?, None)),
        |_, _| {},
    )
}

#[cfg(test)]
pub(super) fn fixture(
    tag: &str,
    full_only: bool,
    corrupted: bool,
    progress: &dyn Fn(u64, Option<u64>),
) -> Result<Verified> {
    use signature::{Ed25519KeyPair, KeyPair};
    let pair = Ed25519KeyPair::from_seed_unchecked(&[1; 32]).unwrap();
    let name = filename(tag, Component::Cli);
    let advertised = filename(
        tag,
        if full_only {
            Component::Gui
        } else {
            Component::Cli
        },
    );
    let sums =
        format!("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  {advertised}\n");
    let sums = sums.as_bytes();
    let bytes = if corrupted { b"abd" } else { b"abc" };
    verify(
        pair.public_key().as_ref(),
        sums,
        pair.sign(sums).as_ref(),
        name,
        |_| {
            assert!(!full_only, "missing artifact must fail before transfer");
            Ok((&bytes[..], Some(3)))
        },
        progress,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use signature::{Ed25519KeyPair, KeyPair};
    #[test]
    fn only_verified_bytes_are_ready_to_stage() {
        let expected = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let received = std::cell::Cell::new(0);
        let mut package = receive_verified_package(
            b"a".as_slice().chain(b"bc".as_slice()),
            expected,
            None,
            |n, _| received.set(n),
        )
        .unwrap();
        assert_eq!(received.get(), 3);
        let mut bytes = Vec::new();
        package.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"abc");
        let error = receive_verified_package(&b"abd"[..], expected, None, |_, _| {})
            .err()
            .unwrap();
        assert_eq!(
            failure_message(error, "Download failed."),
            "Could not verify the update. Nothing was installed."
        );
    }

    #[test]
    fn internal_errors_show_only_the_recovery_action() {
        let error = anyhow::anyhow!("Missing SystemRoot").context("Failed to launch helper");
        assert_eq!(
            failure_message(error, "Install manually."),
            "Install manually."
        );
    }

    #[test]
    fn a_successful_check_lasts_a_day() {
        let dir = crate::support::Home::new();
        let path = dir.path().join("Fleetop/check");
        assert!(due_at(&path, 10));
        remember(&path, "100").unwrap();
        assert!(!due_at(&path, 100 + 23 * 3600));
        // The timer started just before the last check finished.
        assert!(due_at(&path, 95 + 24 * 3600));
        assert!(due_at(&path, 1));
    }
    #[test]
    fn only_newer_stable_tags() {
        let mut r = Release {
            tag_name: format!("v{VERSION}"),
            body: None,
            draft: false,
            prerelease: false,
        };
        assert!(!r.newer());
        for tag in ["v0.0.1", "v99.0.0-beta", "v99.0.0+build", "latest"] {
            r.tag_name = tag.into();
            assert!(!r.newer());
        }
        r.tag_name = "v99.0.0".into();
        assert!(r.newer());
        r.draft = true;
        assert!(!r.newer());
        r.draft = false;
        r.prerelease = true;
        assert!(!r.newer());
    }
    #[test]
    fn standalone_package_matches_cli_distribution() {
        let ext = if cfg!(windows) { "zip" } else { "tar.gz" };
        assert_eq!(
            filename("v1.2.3", Component::Cli),
            format!(
                "fleetop-cli-v1.2.3-{}-{}.{ext}",
                std::env::consts::OS,
                std::env::consts::ARCH
            )
        );
        #[cfg(windows)]
        assert_eq!(
            filename("v1.2.3", Component::Gui),
            "fleetop-v1.2.3-windows-x86_64.exe"
        );
        assert_ne!(
            filename("v1.2.3", Component::Gui),
            filename("v1.2.3", Component::Cli)
        );
    }

    #[test]
    fn signature_binds_digest_version_and_platform() {
        let pair = Ed25519KeyPair::from_seed_unchecked(&[1; 32]).unwrap();
        let key = pair.public_key().as_ref();
        let name = filename("v1.2.3", Component::Gui);
        let sums = format!("abc  {name}\n");
        let sums = sums.as_bytes();
        let sig = pair.sign(sums);
        let verify = |sums: &[u8], name: &str| authenticate(key, sums, sig.as_ref(), name);
        assert_eq!(verify(sums, &name).unwrap(), "abc");
        assert!(verify(b"changed", &name).is_err());
        assert!(verify(sums, &filename("v1.2.4", Component::Gui)).is_err());
        assert!(verify(sums, &name.replace(std::env::consts::ARCH, "other")).is_err());
    }
}
