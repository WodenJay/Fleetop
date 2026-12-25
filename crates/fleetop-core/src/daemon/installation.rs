use super::home;
use serde::{Deserialize, Serialize};
use std::{env, fs, io, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Component {
    Gui,
    Cli,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Installed {
    pub component: Component,
    pub path: PathBuf,
    pub version: String,
}

// A different file at a deleted executable's path must not be launched or updated.
#[derive(Serialize, Deserialize)]
struct Registration {
    client: Installed,
    modified: std::time::SystemTime,
    size: u64,
}

impl Component {
    fn record(self) -> io::Result<PathBuf> {
        // Executable locations are local to this computer, even with roaming settings.
        let root = home()
            .or_else(dirs::data_local_dir)
            .ok_or_else(|| io::Error::other("No installation directory"))?;
        Ok(root.join("Fleetop").join(match self {
            Self::Gui => "gui.json",
            Self::Cli => "cli.json",
        }))
    }

    pub(super) fn installed(self) -> io::Result<Option<Installed>> {
        let bytes = match fs::read(self.record()?) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let record: Registration = serde_json::from_slice(&bytes)?;
        let installed = record.client;
        if installed.component != self || !installed.path.is_absolute() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let metadata = match installed.path.symlink_metadata() {
            Ok(metadata) => metadata,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        if !metadata.is_file()
            || metadata.len() != record.size
            || metadata.modified()? != record.modified
        {
            return Ok(None);
        }
        Ok(Some(installed))
    }

    pub(super) fn register(self) -> io::Result<()> {
        let path = env::current_exe()?;
        #[cfg(target_os = "linux")]
        let path = super::appimage(&path)?.unwrap_or(path);
        let current = Installed {
            component: self,
            path,
            version: crate::VERSION.into(),
        };
        if self.installed()?.as_ref() != Some(&current) {
            current.save()?;
        }
        // External installers replace only their own executable. Move an
        // already-running resident forward, but never start idle monitoring.
        if super::update::DISTRIBUTION
            && home().is_none()
            && let Some(mut client) = super::Client::connect_for_update()?
            && semver::Version::parse(&client.info()?.version)
                .is_ok_and(|running| running < semver::Version::parse(crate::VERSION).unwrap())
        {
            client.finish(super::Request::Restart)?;
            super::Client::start_for_update()?;
        }
        Ok(())
    }
}

impl Installed {
    fn newest(clients: impl IntoIterator<Item = Self>) -> Option<Self> {
        clients
            .into_iter()
            .max_by_key(|client| semver::Version::parse(&client.version).ok())
    }

    pub(super) fn newest_registered() -> io::Result<Option<Self>> {
        Ok(Self::newest(
            [Component::Cli.installed()?, Component::Gui.installed()?]
                .into_iter()
                .flatten(),
        ))
    }

    pub(super) fn resident_executable() -> io::Result<PathBuf> {
        Self::newer_resident()?.map_or_else(env::current_exe, Ok)
    }

    pub(super) fn newer_resident() -> io::Result<Option<PathBuf>> {
        if super::update::DISTRIBUTION
            && home().is_none()
            && let Some(newest) = Self::newest_registered()?
            && semver::Version::parse(&newest.version).ok()
                > semver::Version::parse(crate::VERSION).ok()
        {
            return Ok(Some(newest.path));
        }
        Ok(None)
    }

    pub(super) fn save(&self) -> io::Result<()> {
        let record = self.component.record()?;
        let dir = record.parent().unwrap();
        fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        let metadata = self.path.metadata()?;
        serde_json::to_writer(
            &mut file,
            &Registration {
                client: self.clone(),
                modified: metadata.modified()?,
                size: metadata.len(),
            },
        )?;
        file.persist(record)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn either_client_can_host_the_newest_resident() {
        for (cli, gui, expected) in [
            ("1.2.0", "1.10.0", Component::Gui),
            ("2.0.0", "1.10.0", Component::Cli),
        ] {
            let client = |component, version: &str| Installed {
                component,
                path: PathBuf::new(),
                version: version.into(),
            };
            let installations = [client(Component::Cli, cli), client(Component::Gui, gui)];
            assert_eq!(
                Installed::newest(installations).unwrap().component,
                expected
            );
        }
    }
}
