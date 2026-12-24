use super::Status;
use objc2_foundation::NSURL;
use objc2_service_management::{SMAppService, SMAppServiceStatus};
use std::{env, fs, io, path::PathBuf};

const LABEL: &str = "io.github.WodenJay.Fleetop";

fn path() -> io::Result<PathBuf> {
    dirs::home_dir()
        .map(|dir| {
            dir.join("Library/LaunchAgents")
                .join(format!("{LABEL}.plist"))
        })
        .ok_or_else(|| io::Error::other("No home directory"))
}

fn plist(exe: &str) -> String {
    let exe = exe
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>{LABEL}</string>
<key>AssociatedBundleIdentifiers</key><array><string>{LABEL}</string></array>
<key>ProgramArguments</key><array><string>{exe}</string><string>--autostart</string></array>
<key>RunAtLoad</key><true/>
</dict></plist>
"#
    )
}

fn disabled(overrides: &str) -> bool {
    overrides.lines().any(|line| {
        line.split_once("=>").is_some_and(|(name, value)| {
            name.trim().trim_matches('"') == LABEL && matches!(value.trim(), "true" | "disabled")
        })
    })
}

pub(super) fn read() -> io::Result<Status> {
    let path = path()?;
    if !path.try_exists()? {
        return Ok(Status::Off);
    }
    if objc2::available!(macos = 13.0) {
        let url = NSURL::from_file_path(path).ok_or(io::ErrorKind::InvalidInput)?;
        // SAFETY: available since macOS 13, with a file URL in the user's LaunchAgents.
        let status = unsafe { SMAppService::statusForLegacyURL(&url) };
        if status == SMAppServiceStatus::RequiresApproval {
            return Ok(Status::Blocked);
        }
    } else {
        // Before Ventura, launchd stores overrides separately from the agent plist.
        // SAFETY: getuid takes no arguments and has no preconditions.
        let uid = unsafe { libc::getuid() };
        let overrides = std::process::Command::new("/bin/launchctl")
            .arg("print-disabled")
            .arg(format!("gui/{uid}"))
            .output()?;
        if !overrides.status.success() {
            return Err(io::Error::other("Cannot read launchd overrides"));
        }
        if disabled(&String::from_utf8_lossy(&overrides.stdout)) {
            return Ok(Status::Blocked);
        }
    }
    // A newly installed agent need not be loaded until the next login.
    Ok(Status::On)
}

pub(super) fn set(on: bool) -> io::Result<()> {
    let path = path()?;
    if !on {
        return fs::remove_file(path);
    }
    if objc2::available!(macos = 13.0) && read()? == Status::Blocked {
        // SAFETY: only an explicit user action can request approval on macOS 13+.
        unsafe { SMAppService::openSystemSettingsLoginItems() };
        return Ok(());
    }
    let exe = env::current_exe()?;
    let exe = exe.to_str().ok_or(io::ErrorKind::InvalidInput)?;
    super::install(&path, &plist(exe))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_a_launchd_veto_only_for_fleetop() {
        assert!(disabled(r#""io.github.WodenJay.Fleetop" => true"#));
        assert!(disabled(r#""io.github.WodenJay.Fleetop" => disabled"#));
        assert!(!disabled(
            r#""io.github.WodenJay.Fleetop" => enabled
            "some.other.app" => disabled"#
        ));
    }

    #[test]
    fn agent_passes_the_executable_and_flag_separately() {
        let file = plist("/Apps/A & B.app/Contents/MacOS/fleetop");
        assert!(file.contains("<string>/Apps/A &amp; B.app/Contents/MacOS/fleetop</string>"));
        assert!(file.contains("<string>--autostart</string>"));
        assert!(file.contains("<key>RunAtLoad</key><true/>"));
        assert!(!file.contains("KeepAlive"));
    }
}
