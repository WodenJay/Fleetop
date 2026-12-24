use super::*;

impl Installation {
    pub(super) fn package(full: bool) -> Self {
        #[cfg(windows)]
        return Self::Windows { full };
        #[cfg(unix)]
        if full {
            Self::Desktop(
                if cfg!(target_os = "macos") {
                    "Fleetop.app"
                } else {
                    "Fleetop.AppImage"
                }
                .into(),
            )
        } else {
            Self::Cli
        }
    }

    #[cfg(windows)]
    pub(super) fn stage(&self, file: fs::File, work: &Path) -> Result<()> {
        let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file))?;
        for name in self.names() {
            std::io::copy(
                &mut zip.by_name(name)?,
                &mut fs::File::create_new(work.join(name))?,
            )?;
        }
        Ok(())
    }

    #[cfg(unix)]
    pub(super) fn name(&self) -> &Path {
        match self {
            Self::Cli => Path::new("fleetop"),
            Self::Desktop(name) => name,
        }
    }

    #[cfg(unix)]
    pub(super) fn stage(&self, mut file: fs::File, work: &Path) -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let path = work.join(self.name());
        match self {
            Self::Cli => {
                ensure!(
                    Command::new("/usr/bin/tar")
                        .args(["-xzf", "-", "fleetop"])
                        .current_dir(work)
                        .stdin(file)
                        .status()?
                        .success(),
                    "Invalid CLI archive"
                );
                fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
            }
            #[cfg(target_os = "linux")]
            Self::Desktop(_) => {
                std::io::copy(&mut file, &mut fs::File::create_new(&path)?)?;
                fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
            }
            #[cfg(target_os = "macos")]
            Self::Desktop(_) => {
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
                    fs::rename(work.join("Fleetop.app"), path)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn resident(&self, bin: &Path) -> PathBuf {
        match self {
            #[cfg(windows)]
            Self::Windows { .. } => bin.join("fleetop.exe"),
            #[cfg(unix)]
            Self::Cli => bin.join("fleetop"),
            #[cfg(target_os = "macos")]
            Self::Desktop(name) => bin.join(name).join("Contents/MacOS/fleetop"),
            #[cfg(target_os = "linux")]
            Self::Desktop(name) => bin.join(name),
        }
    }

    pub(super) fn command(&self, path: &Path) -> Command {
        let mut cmd = Command::new(path);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        }
        #[cfg(target_os = "linux")]
        if matches!(self, Self::Desktop(_)) {
            cmd.env_remove("APPDIR")
                .env_remove("APPIMAGE")
                .env_remove("ARGV0")
                .arg("--appimage-extract-and-run");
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
            cmd.arg("--version").stdout(std::process::Stdio::piped());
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
        let cli = self.resident(bin);
        #[cfg(target_os = "linux")]
        if matches!(self, Self::Desktop(_)) {
            let temp = tempfile::tempdir_in(bin)?;
            let link = temp.path().join("fleetop");
            std::os::unix::fs::symlink(&cli, &link)?;
            check(&link, "fleetop")?;
            return check(&cli, "fleetop-gui");
        }
        check(&cli, "fleetop")?;
        #[cfg(windows)]
        if matches!(self, Self::Windows { full: true }) {
            check(&bin.join("fleetop-gui.exe"), "fleetop-gui")?;
        }
        #[cfg(target_os = "macos")]
        if let Self::Desktop(name) = self {
            let app = bin.join(name);
            for path in [&app, &cli] {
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
            check(&cli.with_file_name("fleetop-gui"), "fleetop-gui")?;
        }
        Ok(())
    }
}
