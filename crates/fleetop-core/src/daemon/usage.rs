use serde::{Deserialize, Serialize};
use std::fmt;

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
