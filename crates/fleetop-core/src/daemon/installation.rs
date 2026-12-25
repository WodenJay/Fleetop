use super::home;
use serde::{Deserialize, Serialize};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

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
    #[serde(flatten)]
    active: Executable,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    resident: Option<Executable>,
}

#[derive(Serialize, Deserialize)]
struct Executable {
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
        Ok(self.read(&self.record()?)?.map(|entry| entry.client))
    }

    fn read(self, path: &Path) -> io::Result<Option<Executable>> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let record: Registration = serde_json::from_slice(&bytes)?;
        Ok(record.active.valid(self)?.then_some(record.active))
    }

    fn candidate(self, path: &Path) -> Option<Executable> {
        let record: Registration = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
        [Some(record.active), record.resident]
            .into_iter()
            .flatten()
            .filter(|exe| exe.valid(self).unwrap_or(false))
            .max_by_key(|exe| exe.client.version_number())
    }

    fn resident_at(self, path: &Path) -> Option<Installed> {
        Some(self.candidate(path)?.client)
    }

    pub(super) fn resident(self) -> Option<Installed> {
        self.resident_at(&self.record().ok()?)
    }

    pub(super) fn register(self, explicit: bool) -> io::Result<()> {
        let path = env::current_exe()?;
        #[cfg(target_os = "linux")]
        let path = super::appimage(&path)?.unwrap_or(path);
        let current = Installed {
            component: self,
            path,
            version: crate::VERSION.into(),
        };
        let changed = self.installed().ok().flatten().as_ref() != Some(&current);
        if changed {
            current.save()?;
        }
        // External installers replace only their own executable. Move an
        // already-running resident forward, but never start idle monitoring.
        if (explicit || (self == Self::Gui && changed))
            && super::update::DISTRIBUTION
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

impl Executable {
    fn valid(&self, component: Component) -> io::Result<bool> {
        if self.client.component != component || !self.client.path.is_absolute() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let metadata = match self.client.path.symlink_metadata() {
            Ok(metadata) => metadata,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e),
        };
        Ok(metadata.is_file()
            && metadata.len() == self.size
            && metadata.modified()? == self.modified)
    }
}

impl Installed {
    fn version_number(&self) -> Option<semver::Version> {
        semver::Version::parse(&self.version).ok()
    }

    fn newest(clients: impl IntoIterator<Item = Self>) -> Option<Self> {
        clients.into_iter().max_by_key(Self::version_number)
    }

    pub(super) fn newest_registered() -> Option<Self> {
        Self::newest(
            [Component::Cli, Component::Gui]
                .into_iter()
                .filter_map(Component::resident),
        )
    }

    pub(super) fn resident_executable() -> io::Result<PathBuf> {
        Self::newer_resident().map_or_else(env::current_exe, Ok)
    }

    pub(super) fn newer_resident() -> Option<PathBuf> {
        if !super::update::DISTRIBUTION || home().is_some() {
            return None;
        }
        let newest = Self::newest_registered()?;
        (newest.version_number()? > semver::Version::parse(crate::VERSION).ok()?)
            .then_some(newest.path)
    }

    pub(super) fn save(&self) -> io::Result<()> {
        self.save_at(&self.component.record()?)
    }

    fn save_at(&self, record: &Path) -> io::Result<()> {
        // The active portable copy is the update target. Keep a newer valid
        // executable as the resident even when a user opens an older copy.
        let resident = self
            .component
            .candidate(record)
            .filter(|exe| exe.client.version_number() > self.version_number());
        let dir = record.parent().unwrap();
        fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        let metadata = self.path.metadata()?;
        serde_json::to_writer(
            &mut file,
            &Registration {
                active: Executable {
                    client: self.clone(),
                    modified: metadata.modified()?,
                    size: metadata.len(),
                },
                resident,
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
    fn opening_an_older_portable_copy_preserves_the_newer_resident() -> io::Result<()> {
        let dir = crate::support::Home::new();
        let record = dir.path().join("gui.json");
        let newer = Installed {
            component: Component::Gui,
            path: dir.path().join("new"),
            version: "2.0.0".into(),
        };
        let older = Installed {
            component: Component::Gui,
            path: dir.path().join("old"),
            version: "1.0.0".into(),
        };
        fs::write(&newer.path, b"new")?;
        fs::write(&older.path, b"old")?;
        newer.save_at(&record)?;
        older.save_at(&record)?;
        assert_eq!(Component::Gui.read(&record)?.unwrap().client, older);
        assert_eq!(Component::Gui.resident_at(&record), Some(newer.clone()));
        fs::write(&newer.path, b"replaced")?;
        assert_eq!(Component::Gui.resident_at(&record), Some(older));
        fs::write(&record, b"invalid")?;
        assert_eq!(Component::Gui.resident_at(&record), None);
        Ok(())
    }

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
