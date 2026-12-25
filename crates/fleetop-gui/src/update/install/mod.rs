// A previous single-client release may still be waiting for its GUI acknowledgment.
mod handoff;
pub use handoff::Resume;

fn destination() -> anyhow::Result<std::path::PathBuf> {
    #[cfg(unix)]
    use anyhow::Context;
    let exe = std::env::current_exe()?;
    #[cfg(windows)]
    return Ok(exe);
    #[cfg(target_os = "macos")]
    {
        let bundle = exe
            .ancestors()
            .nth(3)
            .context("Not running from an app bundle")?;
        anyhow::ensure!(
            bundle.extension().is_some_and(|s| s == "app")
                && exe.ends_with("Contents/MacOS/fleetop-gui"),
            "Not running from an app bundle"
        );
        Ok(bundle.to_owned())
    }
    #[cfg(target_os = "linux")]
    crate::appimage(&exe)?.context("Not running from an AppImage")
}
