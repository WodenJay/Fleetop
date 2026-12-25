use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
pub struct Entry {
    pub updated: i64,
    pub previous: Option<String>,
    pub version: String,
    pub automatic: bool,
}

pub fn path() -> PathBuf {
    super::super::home()
        .or_else(dirs::data_local_dir)
        .expect("locate local data directory")
        .join("Fleetop/update-history.jsonl")
}

pub(super) fn record(
    path: &Path,
    previous: Option<String>,
    version: &str,
    automatic: bool,
) -> io::Result<()> {
    let entry = Entry {
        updated: time::OffsetDateTime::now_utc().unix_timestamp(),
        previous,
        version: version.into(),
        automatic,
    };
    let mut file = fs::File::options().create(true).append(true).open(path)?;
    // Separate this entry even if the previous write was interrupted.
    let mut line = Vec::new();
    if file.metadata()?.len() != 0 {
        line.push(b'\n');
    }
    serde_json::to_writer(&mut line, &entry)?;
    file.write_all(&line)
}

pub fn read(path: &Path) -> io::Result<Vec<Entry>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    // An incomplete write must not hide earlier updates.
    Ok(bytes
        .split(|&b| b == b'\n')
        .rev()
        .filter_map(|line| serde_json::from_slice(line).ok())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_append_does_not_swallow_the_next_update() -> io::Result<()> {
        let dir = crate::support::Home::new();
        let path = dir.path().join("history");
        fs::write(&path, b"{\"updated\":")?;
        record(&path, None, "0.8.0", true)?;
        assert_eq!(read(&path)?.len(), 1);
        Ok(())
    }

    #[test]
    fn history_keeps_legacy_and_automatic_updates_newest_first() -> std::io::Result<()> {
        let dir = crate::support::Home::new();
        let path = dir.path().join("history");
        assert!(read(&path)?.is_empty());

        record(&path, None, "0.7.1", false)?;
        record(&path, Some("0.7.1".into()), "0.8.0", true)?;

        let entries = read(&path)?;
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].previous.as_deref(), Some("0.7.1"));
        assert_eq!(entries[0].version, "0.8.0");
        assert!(entries[0].automatic);
        assert!(entries[0].updated > 0);
        assert_eq!(entries[1].previous, None);
        assert!(!entries[1].automatic);
        Ok(())
    }
}
