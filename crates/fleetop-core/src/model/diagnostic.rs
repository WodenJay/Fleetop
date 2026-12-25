use super::{Snapshot, Vendor};
use serde::{Deserialize, Serialize};

/// Scoped to the enclosing Snapshot's SSH alias. Never carry tool output to clients.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub vendor: Vendor,
    pub index: Option<String>,
    pub measurement: Measurement,
    pub code: Cause,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Measurement {
    Inventory,
    Processes,
    Telemetry,
    Utilization,
    UsedMemory,
    TotalMemory,
    Temperature,
    Power,
    PowerLimit,
    Fan,
    CoreClock,
    MemoryClock,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cause {
    ToolAbsent,
    NoDevices,
    Unsupported,
    Incomplete,
    QueryFailed,
    Malformed,
    PermissionDenied,
    TimedOut,
    DriverUnavailable,
}

impl Cause {
    pub fn is_failure(self) -> bool {
        !matches!(
            self,
            Self::ToolAbsent | Self::NoDevices | Self::Unsupported | Self::Incomplete
        )
    }
}

impl Measurement {
    pub fn label(self) -> &'static str {
        match self {
            Measurement::Inventory => "inventory",
            Measurement::Processes => "processes",
            Measurement::Telemetry => "telemetry",
            Measurement::Utilization => "utilization",
            Measurement::UsedMemory => "memory usage",
            Measurement::TotalMemory => "memory capacity",
            Measurement::Temperature => "temperature",
            Measurement::Power => "power",
            Measurement::PowerLimit => "power limit",
            Measurement::Fan => "fan",
            Measurement::CoreClock => "core clock",
            Measurement::MemoryClock => "memory clock",
        }
    }
}

impl Diagnostic {
    pub fn message(&self) -> String {
        let scope = self.index.as_ref().map_or_else(
            || self.vendor.label().to_owned(),
            |id| self.vendor.device_label(id),
        );
        let measurement = self.measurement.label();
        let reason = match self.code {
            Cause::ToolAbsent => "tool absent",
            Cause::NoDevices => "no devices",
            Cause::Unsupported => "unsupported",
            Cause::Incomplete => "limited visibility",
            Cause::QueryFailed => "query failed",
            Cause::Malformed => "invalid response",
            Cause::PermissionDenied => "permission denied",
            Cause::TimedOut => "timed out",
            Cause::DriverUnavailable => "driver unavailable",
        };
        format!("{scope} {measurement}: {reason}")
    }
}

impl Snapshot {
    pub(crate) fn report(
        &mut self,
        vendor: Vendor,
        index: Option<String>,
        measurement: Measurement,
        code: Cause,
    ) {
        if code.is_failure() && !self.vendor_errors.contains(&vendor) {
            self.vendor_errors.push(vendor);
        }
        let diagnostic = Diagnostic {
            vendor,
            index,
            measurement,
            code,
        };
        if !self.diagnostics.contains(&diagnostic) {
            self.diagnostics.push(diagnostic);
        }
    }

    pub fn inventory_failed(&self) -> bool {
        self.diagnostics
            .iter()
            .any(|d| d.measurement == Measurement::Inventory && d.code.is_failure())
    }
}
