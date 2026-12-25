use super::*;

impl Installed {
    pub(super) fn destination(&self) -> Result<&Path> {
        #[cfg(target_os = "macos")]
        if self.component == Component::Gui {
            let bundle = self.path.ancestors().nth(3).context("Not an app bundle")?;
            ensure!(
                bundle.extension().is_some_and(|e| e == "app")
                    && self.path == bundle.join("Contents/MacOS/fleetop-gui"),
                "Not an app bundle"
            );
            return Ok(bundle);
        }
        Ok(&self.path)
    }

    pub(super) fn stage(&self, mut file: fs::File, work: &Path) -> Result<()> {
        let path = work.join(
            self.destination()?
                .file_name()
                .context("Missing filename")?,
        );
        match self.component {
            #[cfg(windows)]
            Component::Cli => {
                let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file))?;
                std::io::copy(
                    &mut zip.by_name("fleetop.exe")?,
                    &mut fs::File::create_new(&path)?,
                )?;
            }
            #[cfg(unix)]
            Component::Cli => {
                ensure!(
                    path.file_name().is_some_and(|name| name == "fleetop"),
                    "Invalid CLI path"
                );
                ensure!(
                    Command::new("/usr/bin/tar")
                        .args(["-xzf", "-", "fleetop"])
                        .current_dir(work)
                        .stdin(file)
                        .status()?
                        .success(),
                    "Invalid CLI archive"
                );
            }
            #[cfg(not(target_os = "macos"))]
            Component::Gui => {
                std::io::copy(&mut file, &mut fs::File::create_new(&path)?)?;
            }
            #[cfg(target_os = "macos")]
            Component::Gui => {
                let zip = work.join("update.zip");
                std::io::copy(&mut file, &mut fs::File::create_new(&zip)?)?;
                ensure!(
                    Command::new("/usr/bin/ditto")
                        .args(["-x", "-k"])
                        .arg(&zip)
                        .arg(work)
                        .status()?
                        .success(),
                    "Invalid bundle archive"
                );
                fs::remove_file(zip)?;
                if path != work.join("Fleetop.app") {
                    fs::rename(work.join("Fleetop.app"), &path)?;
                }
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
        }
        Ok(())
    }

    pub(super) fn resident(&self, bin: &Path) -> Result<PathBuf> {
        let destination = self.destination()?;
        Ok(bin.join(
            self.path
                .strip_prefix(destination.parent().context("Missing directory")?)?,
        ))
    }

    pub(super) fn command(&self, path: &Path) -> Command {
        #[cfg(target_os = "linux")]
        let mut cmd = if self.component == Component::Gui {
            daemon::appimage_command(path)
        } else {
            Command::new(path)
        };
        #[cfg(not(target_os = "linux"))]
        let mut cmd = Command::new(path);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        }
        cmd.stdin(std::process::Stdio::null());
        cmd
    }

    pub(super) fn check(&self, bin: &Path, version: &str) -> Result<()> {
        self.verify(bin, version, false)
    }

    pub(super) fn verify(&self, bin: &Path, version: &str, startup: bool) -> Result<()> {
        let check = |path: &Path, name: &str| -> Result<()> {
            use std::io::Read;
            let mut cmd = self.command(path);
            cmd.env("FLEETOP_UPDATE_PROBE", "1")
                .arg("--version")
                .stdout(std::process::Stdio::piped());
            let probe = startup && name == "fleetop-gui";
            if probe {
                cmd.arg("--check-startup");
            }
            #[cfg(windows)]
            let child = crate::process::spawn(&mut cmd)?;
            #[cfg(unix)]
            let child = {
                use std::os::unix::process::CommandExt;
                cmd.process_group(0).spawn()?
            };
            let mut child = helper::Owned(child);
            helper::wait(|| !matches!(child.0.try_wait(), Ok(None)))?;
            let mut output = String::new();
            child.0.stdout.take().unwrap().read_to_string(&mut output)?;
            let expected = if probe { " ready" } else { "" };
            ensure!(
                child.0.wait()?.success() && output.trim() == format!("{name} {version}{expected}"),
                "{name} validation failed"
            );
            Ok(())
        };
        let exe = self.resident(bin)?;
        if self.component == Component::Cli {
            return check(&exe, "fleetop");
        }
        #[cfg(target_os = "macos")]
        {
            let app = bin.join(self.destination()?.file_name().context("Missing bundle")?);
            for path in [&app, &exe] {
                ensure!(
                    Command::new("/usr/bin/codesign")
                        .args(["--verify", "--strict"])
                        .arg(path)
                        .status()?
                        .success(),
                    "Invalid signature"
                );
            }
            for (key, value) in [
                ("CFBundleExecutable", "fleetop-gui"),
                ("CFBundleIdentifier", "io.github.WodenJay.Fleetop"),
                ("CFBundleVersion", version),
            ] {
                let out = Command::new("/usr/bin/plutil")
                    .args(["-extract", key, "raw", "-o", "-"])
                    .arg(app.join("Contents/Info.plist"))
                    .output()?;
                ensure!(
                    out.status.success() && std::str::from_utf8(&out.stdout)?.trim() == value,
                    "Invalid bundle identity"
                );
            }
        }
        check(&exe, "fleetop-gui")
    }
}
