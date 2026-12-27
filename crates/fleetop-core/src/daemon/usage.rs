use crate::{
    settings::{self, SettingsFile},
    transport::Traffic,
};
use serde::{Deserialize, Serialize};
use std::{fmt, io};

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

pub(super) fn open() -> io::Result<(SettingsFile, NetworkUsage)> {
    let path = settings::path().ok_or_else(|| io::Error::other("No settings directory"))?;
    SettingsFile::open(&path.with_file_name("usage.json"))
}

pub(super) struct UsageMeter {
    pub traffic: Traffic,
    storage: Option<(SettingsFile, NetworkUsage)>,
}

impl UsageMeter {
    pub fn new() -> Self {
        // An unreadable counter must neither block monitoring nor overwrite history.
        let storage = open()
            .inspect_err(|e| eprintln!("Cannot load network usage: {e}"))
            .ok();
        let traffic = Traffic::default();
        if let Some((_, saved)) = &storage {
            traffic.set_bytes(saved.bytes);
        }
        Self { traffic, storage }
    }

    pub fn total(&self) -> Option<NetworkUsage> {
        self.storage.as_ref().map(|_| NetworkUsage {
            bytes: self.traffic.bytes(),
        })
    }

    pub fn checkpoint(&mut self) {
        if let Some((file, saved)) = &mut self.storage {
            let bytes = self.traffic.bytes();
            if bytes != saved.bytes {
                match file.save(&NetworkUsage { bytes }) {
                    Ok(()) => saved.bytes = bytes,
                    Err(e) => eprintln!("Cannot save network usage: {e}"),
                }
            }
        }
    }

    pub fn reset(&mut self) -> io::Result<()> {
        let (file, saved) = self
            .storage
            .as_mut()
            .ok_or_else(|| io::Error::other("Network usage unavailable."))?;
        // The collector and this change run on the same local executor. No pipe
        // can advance between the durable reset and the in-memory reset.
        file.save(&NetworkUsage::default())?;
        saved.bytes = 0;
        self.traffic.set_bytes(0);
        Ok(())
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
