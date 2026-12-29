use crate::model::{Cause, DeviceId, Gpu, Measurement, Memory, Snapshot, Vendor};

// Stage inventory until the query succeeds. A tool can print usable-looking
// rows before exiting with an error, including during a driver reset.
pub(super) struct Inventory {
    pub vendor: Vendor,
    devices: Vec<(Gpu, Option<usize>)>,
    malformed: bool,
    ambiguous: std::collections::BTreeSet<String>,
    no_devices: bool,
    readings: Vec<(String, Measurement, Cause)>,
}

impl Inventory {
    pub fn new(vendor: Vendor) -> Self {
        Self {
            vendor,
            devices: Vec::new(),
            malformed: false,
            ambiguous: Default::default(),
            no_devices: false,
            readings: Vec::new(),
        }
    }

    pub fn read(&mut self, row: &str, slot: Option<usize>) {
        if row.trim().is_empty() {
            return;
        }
        if self.vendor == Vendor::Nvidia && row.trim() == "No devices were found" {
            self.no_devices = true;
        } else if let Some(gpu) = device(self.vendor, row, &mut self.readings) {
            for (other, _) in &self.devices {
                if other.id == gpu.id || other.index == gpu.index {
                    self.ambiguous.insert(other.index.clone());
                    self.ambiguous.insert(gpu.index.clone());
                }
            }
            self.devices.push((gpu, slot));
        } else {
            self.malformed = true;
        }
    }

    pub fn finish(&mut self, host: &mut Snapshot, status: &str, mut slots: Option<&mut [bool]>) {
        let reason = if status == "127" {
            Cause::ToolAbsent
        } else if self.no_devices && self.devices.is_empty() && !self.malformed {
            Cause::NoDevices
        } else if status != "0" {
            cause(status)
        } else if self.devices.is_empty() && !self.malformed {
            Cause::NoDevices
        } else {
            if !self.ambiguous.is_empty() {
                self.devices
                    .retain(|(g, _)| !self.ambiguous.contains(&g.index));
                self.readings
                    .retain(|(index, _, _)| !self.ambiguous.contains(index));
                self.malformed = true;
            }
            if self.malformed || self.no_devices {
                host.report(self.vendor, None, Measurement::Inventory, Cause::Malformed);
            }
            host.gpus.extend(self.devices.drain(..).map(|(gpu, slot)| {
                if let (Some(slots), Some(slot)) = (&mut slots, slot) {
                    slots[slot] = true;
                }
                gpu
            }));
            for (index, field, code) in self.readings.drain(..) {
                host.report(self.vendor, Some(index), field, code);
            }
            return;
        };
        host.report(self.vendor, None, Measurement::Inventory, reason);
    }
}

pub(super) fn cause(status: &str) -> Cause {
    match status {
        "124" | "137" | "timeout" => Cause::TimedOut,
        "denied" | "126" => Cause::PermissionDenied,
        "driver" | "9" => Cause::DriverUnavailable,
        "malformed" | "65" => Cause::Malformed,
        _ => Cause::QueryFailed,
    }
}

fn missing(value: &str) -> Option<Cause> {
    match value {
        "" | "-" => None,
        "NA" | "N/A" | "[N/A]" | "[Not Supported]" | "Not Supported" => Some(Cause::Unsupported),
        "[Insufficient Permissions]" => Some(Cause::PermissionDenied),
        _ => Some(Cause::Malformed),
    }
}

pub(super) fn conditions(host: &mut Snapshot, vendor: Vendor, row: &str) {
    if let Some(reason) = row.strip_prefix("inventory-failed ") {
        host.report(vendor, None, Measurement::Inventory, cause(reason));
        return;
    }
    if let Some(reason) = row.strip_prefix("query-failed") {
        host.report(vendor, None, Measurement::Telemetry, cause(reason.trim()));
        return;
    }
    let (index, values) = row.split_once(',').unwrap_or((row, ""));
    let index = index.trim();
    let mut fields = values.split(',').map(str::trim);
    let Some(gpu) = host
        .gpus
        .iter_mut()
        .find(|g| g.id.vendor == vendor && g.index == index)
    else {
        host.report(vendor, None, Measurement::Telemetry, Cause::Malformed);
        return;
    };
    let watts = |s: &str| s.parse::<f32>().ok().filter(|n| n.is_finite() && *n >= 0.);
    gpu.temperature_c = fields.next().and_then(|s| s.parse().ok());
    gpu.power_w = fields.next().and_then(watts);
    gpu.power_limit_w = fields.next().and_then(watts);
    gpu.fan_percent = fields.next().and_then(|s| s.parse().ok());
    gpu.sm_clock_mhz = fields.next().and_then(|s| s.parse().ok());
    gpu.memory_clock_mhz = fields.next().and_then(|s| s.parse().ok());
    let readings = [
        (Measurement::Temperature, gpu.temperature_c.is_some()),
        (Measurement::Power, gpu.power_w.is_some()),
        (Measurement::PowerLimit, gpu.power_limit_w.is_some()),
        (Measurement::Fan, gpu.fan_percent.is_some()),
        (Measurement::CoreClock, gpu.sm_clock_mhz.is_some()),
        (Measurement::MemoryClock, gpu.memory_clock_mhz.is_some()),
    ];
    if values.is_empty() || fields.next().is_some() {
        host.report(
            vendor,
            Some(index.into()),
            Measurement::Telemetry,
            Cause::Malformed,
        );
    }
    for ((field, valid), value) in readings.into_iter().zip(values.split(',')) {
        if !valid && let Some(code) = missing(value.trim()) {
            host.report(vendor, Some(index.into()), field, code);
        }
    }
}

// The physical --query-gpu output has one row per device, including MIG hosts.
fn device(
    vendor: Vendor,
    row: &str,
    readings: &mut Vec<(String, Measurement, Cause)>,
) -> Option<Gpu> {
    let mut fields = row.split(',').map(str::trim);
    let index = fields.next()?;
    if index.is_empty()
        || index.contains(char::is_whitespace)
        || (vendor == Vendor::Nvidia && index.parse::<u32>().is_err())
    {
        return None;
    }
    let mut gpu = Gpu {
        index: index.into(),
        model: match fields.next()? {
            "" | "-" | "N/A" | "[N/A]" | "[Not Supported]" => "—",
            model => model,
        }
        .into(),
        // A positive fraction must not become an idle reading on the integer display.
        utilization: fields
            .next()?
            .parse::<f64>()
            .ok()
            .filter(|value| (0.0..=100.0).contains(value))
            .map(|value| (value.round() as u8).max(u8::from(value > 0.))),
        memory: Memory {
            used_mib: fields.next()?.parse().ok(),
            total_mib: fields.next()?.parse().ok(),
        },
        ..Default::default()
    };
    // Older NVIDIA drivers omit the MIG field but still report a UUID.
    let mode = fields.next();
    gpu.mig_known = vendor == Vendor::Nvidia && matches!(mode, Some("Enabled" | "Disabled"));
    gpu.mig_enabled = gpu.mig_known && mode == Some("Enabled");
    let physical = fields
        .next()
        .or_else(|| mode.filter(|s| s.starts_with("GPU-")))
        .filter(|s| !matches!(*s, "-" | "N/A" | "[N/A]" | "[Not Supported]"))
        .unwrap_or(index);
    if physical.is_empty() || fields.next().is_some() {
        return None;
    }
    gpu.id = DeviceId {
        vendor,
        physical: physical.into(),
    };
    for ((field, valid), value) in [
        (Measurement::Utilization, gpu.utilization.is_some()),
        (Measurement::UsedMemory, gpu.memory.used_mib.is_some()),
        (Measurement::TotalMemory, gpu.memory.total_mib.is_some()),
    ]
    .into_iter()
    .zip(row.split(',').skip(2))
    {
        if !valid && let Some(code) = missing(value.trim()) {
            readings.push((index.into(), field, code));
        }
    }
    Some(gpu)
}
