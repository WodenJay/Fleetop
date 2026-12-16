mod install;
#[cfg(unix)]
pub use install::run_helper;
pub use install::{restart, restart_dir, window_opened};

use anyhow::{Context, Result, ensure};
use reqwest::{StatusCode, blocking::Client};
use ring::{digest, signature};
use semver::Version;
use serde::Deserialize;
use std::{
    fs,
    io::{Read, Seek, Write},
    path::Path,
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

fn due(path: &Path, now: u64, manual: bool) -> bool {
    if !manual
        && let Some(last) = fs::read_to_string(path)
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
        && last <= now
        && now - last < 86400
    {
        return false;
    }
    // An unwritable cache must not disable checks.
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent).and_then(|_| fs::write(path, now.to_string()));
    }
    true
}

pub fn check(manual: bool) -> Result<Option<Release>> {
    if crate::UI_SMOKE.get().is_some() {
        return Ok(None);
    }
    if let Some(dir) = dirs::cache_dir()
        && !due(
            &dir.join("Fleetop/last-check"),
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs(),
            manual,
        )
    {
        return Ok(None);
    }
    let response = client(20)?.get(API).send()?;
    if response.status() == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let release: Release = serde_json::from_reader(response.error_for_status()?.take(2_000_000))?;
    Ok(release.newer().then_some(release))
}

fn filename(tag: &str) -> String {
    let ext = if cfg!(target_os = "linux") {
        "AppImage"
    } else {
        "zip"
    };
    format!(
        "fleetop-{tag}-{}-{}.{ext}",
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

pub struct Verified(fs::File);

pub fn download(tag: &str, progress: impl Fn(u64, Option<u64>)) -> Result<Verified> {
    ensure!(DISTRIBUTION, "Use Cargo to update this installation");
    let client = client(600)?;
    let name = filename(tag);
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
    let expected = authenticate(include_bytes!("public.key"), &sums, &sig, &name)?;
    let response = get(&name)?;
    let total = response.content_length();
    receive_verified_package(response, &expected, total, progress)
}

fn receive_verified_package(
    mut response: impl Read,
    expected: &str,
    total: Option<u64>,
    progress: impl Fn(u64, Option<u64>),
) -> Result<Verified> {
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
    ensure!(expected == actual, "Downloaded update failed verification");
    package.rewind()?;
    Ok(Verified(package))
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
        package.0.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"abc");
        assert!(receive_verified_package(&b"abd"[..], expected, None, |_, _| {}).is_err());
    }

    #[test]
    fn daily_check_survives_restart_and_manual_bypasses_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("check");
        assert!(due(&path, 10, false));
        assert!(!due(&path, 86409, false));
        assert!(due(&path, 86410, false));
        assert!(due(&path, 86411, true));
        assert!(due(&path, 1, false));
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
    fn signature_binds_digest_version_and_platform() {
        let pair = Ed25519KeyPair::from_seed_unchecked(&[1; 32]).unwrap();
        let key = pair.public_key().as_ref();
        let name = filename("v1.2.3");
        let sums = format!("abc  {name}\n");
        let sums = sums.as_bytes();
        let sig = pair.sign(sums);
        let verify = |sums: &[u8], name: &str| authenticate(key, sums, sig.as_ref(), name);
        assert_eq!(verify(sums, &name).unwrap(), "abc");
        assert!(verify(b"changed", &name).is_err());
        assert!(verify(sums, &filename("v1.2.4")).is_err());
        assert!(verify(sums, &name.replace(std::env::consts::ARCH, "other")).is_err());
    }
}
