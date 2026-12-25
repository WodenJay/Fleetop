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

    pub(super) fn register(self, align: bool) -> io::Result<()> {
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
        if align && super::update::DISTRIBUTION && home().is_none() {
            super::update::align_installation()?;
        }
        Ok(())
    }
}

impl Installed {
    pub(super) fn all() -> io::Result<Vec<Self>> {
        [Component::Cli, Component::Gui]
            .into_iter()
            .filter_map(|component| component.installed().transpose())
            .collect()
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
