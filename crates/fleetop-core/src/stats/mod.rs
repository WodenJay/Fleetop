mod period;
mod query;
mod store;
mod traffic;
pub(crate) use store::{Batch, Store};
mod report;
mod sort;
pub use period::{Period, Range, date, day_start};
pub use report::*;
pub use sort::Column;
#[cfg(test)]
mod tests;
use std::{io, path::PathBuf};

fn path() -> io::Result<PathBuf> {
    let path = crate::settings::path()
        .ok_or_else(|| io::Error::other("No settings directory"))?
        .with_file_name("statistics.sqlite");
    std::fs::create_dir_all(path.parent().unwrap())?;
    Ok(path)
}

pub(crate) fn open() -> io::Result<Store> {
    Store::open(&path()?).map_err(io::Error::other)
}

pub(crate) fn anonymous(host: &crate::model::Snapshot, id: &crate::model::DeviceId) -> bool {
    host.processes
        .iter()
        .flatten()
        .any(|job| job.user.is_none() && job.devices.iter().any(|device| &device.id == id))
}

pub(crate) fn now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

impl Query {
    pub fn validate_period(&self) -> Result<(), String> {
        let now = now();
        period::windows(&self.period, self.offset, now, now).map(|_| ())
    }
}

pub fn query(q: &Query) -> io::Result<Report> {
    q.validate_period()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    let aliases = crate::inventory::discover();
    let store = open()?;
    store.db.execute_batch("BEGIN").map_err(io::Error::other)?;
    let result = store.report(q, now(), &aliases).map_err(io::Error::other);
    store
        .db
        .execute_batch("ROLLBACK")
        .map_err(io::Error::other)?;
    result
}

pub fn reset() -> io::Result<()> {
    let mut store = open()?;
    store.clear(now() + 1).map_err(io::Error::other)?;
    let old = store.path.with_file_name("usage.bytes");
    if old.exists() {
        std::fs::remove_file(old)?;
    }
    Ok(())
}

pub fn open_folder() -> io::Result<()> {
    let path = path()?;
    let program = if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut cmd = std::process::Command::new(program);
    cmd.arg(path.parent().unwrap());
    #[cfg(windows)]
    let mut child = {
        use std::os::windows::process::CommandExt;
        crate::process::spawn(cmd.creation_flags(0x08000000))?
    };
    #[cfg(not(windows))]
    let mut child = cmd.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
