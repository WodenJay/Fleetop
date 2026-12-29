mod codec;
mod period;
mod query;
mod store;
mod traffic;
pub(crate) use store::{Batch, Observation, Store};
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

pub(crate) fn now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

impl Query {
    pub fn validate_period(&self) -> Result<(), String> {
        let now = now();
        period::windows(&self.period, self.offset, now, now).map(|_| ())
    }
}

pub enum Calendar {
    Off,
    RangeEnd,
    Day(String),
}

pub struct Reports {
    pub report: Report,
    pub year: Option<Report>,
    pub sync_pending: Vec<String>,
}

pub fn query(q: &Query, calendar: Calendar) -> io::Result<Reports> {
    q.validate_period()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    let mut sync_pending = Vec::new();
    if let Some(mut client) = crate::daemon::Client::connect()? {
        sync_pending = client.sync_stats()?;
        if let Some(server) = &q.server {
            sync_pending.retain(|alias| alias == server);
        }
    }

    // The report and its calendar must see the same history after a single sync.
    let aliases = crate::inventory::discover();
    let store = open()?;
    let transaction = store.db.unchecked_transaction().map_err(io::Error::other)?;
    let now = now();
    let read = |query: &Query| store.report(query, now, &aliases).map_err(io::Error::other);
    let report = read(q)?;
    let day = match calendar {
        Calendar::Off => None,
        Calendar::RangeEnd => Some(date((report.range.end - 1).max(report.range.start))),
        Calendar::Day(day) => Some(day),
    };
    let year = if let Some(day) = day {
        let year = day
            .get(..4)
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        Some(read(&Query {
            period: Period::Custom {
                from: format!("{year}-01-01"),
                to: format!("{year}-12-31"),
            },
            offset: 0,
            ..q.clone()
        })?)
    } else {
        None
    };
    transaction.rollback().map_err(io::Error::other)?;
    Ok(Reports {
        report,
        year,
        sync_pending,
    })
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
