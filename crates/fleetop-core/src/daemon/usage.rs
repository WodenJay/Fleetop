use crate::{settings, transport::Traffic};
use serde::{Deserialize, Serialize};
use std::{fmt, io, path::PathBuf};

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
pub struct NetworkUsage {
    pub bytes: u64,
}

impl fmt::Display for NetworkUsage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.bytes == 0 {
            return f.write_str("0 KB");
        }
        if self.bytes < 100 {
            return f.write_str("<0.1 KB");
        }
        let mut value = self.bytes as f64 / 1000.;
        for unit in ["KB", "MB"] {
            if (value * 10.).round() < 10_000. {
                return write!(f, "{value:.1} {unit}");
            }
            value /= 1000.;
        }
        write!(f, "{value:.1} GB")
    }
}

fn path() -> io::Result<PathBuf> {
    settings::path()
        .map(|path| path.with_file_name("usage.bytes"))
        .ok_or_else(|| io::Error::other("No settings directory"))
}

pub(super) fn meter() -> Traffic {
    path()
        .and_then(|path| Traffic::open(&path))
        .inspect_err(|e| eprintln!("Cannot load network usage: {e}"))
        .unwrap_or_default()
}

impl NetworkUsage {
    pub fn reset() -> io::Result<Self> {
        match Traffic::open(&path()?) {
            Ok(traffic) => traffic.reset()?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        Ok(Self::default())
    }

    pub fn load() -> io::Result<Self> {
        Ok(Self {
            bytes: Traffic::saved(&path()?)?,
        })
    }
}

#[test]
fn network_usage_uses_decimal_units_and_promotes_rounded_totals() {
    let display = |bytes| NetworkUsage { bytes }.to_string();
    assert_eq!(display(0), "0 KB");
    assert_eq!(display(12), "<0.1 KB");
    assert_eq!(display(12_400), "12.4 KB");
    assert_eq!(display(999_999), "1.0 MB");
    assert_eq!(display(128_600_000), "128.6 MB");
    assert_eq!(display(1_000_000_000), "1.0 GB");
}
