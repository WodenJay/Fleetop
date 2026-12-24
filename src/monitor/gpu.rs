use crate::model::{DeviceId, Gpu, Memory, Snapshot, Vendor};

// Stage inventory until the query succeeds. A tool can print usable-looking
// rows before exiting with an error, including during a driver reset.
pub(super) struct Inventory {
    pub vendor: Vendor,
    devices: Vec<Gpu>,
    malformed: bool,
    no_devices: bool,
}

impl Inventory {
    pub fn new(vendor: Vendor) -> Self {
        Self {
            vendor,
            devices: Vec::new(),
            malformed: false,
            no_devices: false,
        }
    }

    pub fn read(&mut self, row: &str) {
        if row.trim().is_empty() {
            return;
        }
        if self.vendor == Vendor::Nvidia && row.trim() == "No devices were found" {
            self.no_devices = true;
        } else if let Some(gpu) = device(self.vendor, row)
            && !self
                .devices
                .iter()
                .any(|g| g.id == gpu.id || g.index == gpu.index)
        {
            self.devices.push(gpu);
        } else {
            self.malformed = true;
        }
    }

    pub fn finish(&mut self, host: &mut Snapshot, status: &str) {
        if !self.malformed && !self.no_devices && status == "0" {
            host.gpus.append(&mut self.devices);
        } else if status != "127"
            && !(self.no_devices && self.devices.is_empty() && !self.malformed)
        {
            host.vendor_errors.push(self.vendor);
        }
    }
}

pub(super) fn conditions(host: &mut Snapshot, vendor: Vendor, row: &str) {
    if row == "query-failed" {
        if !host.vendor_errors.contains(&vendor) {
            host.vendor_errors.push(vendor);
        }
        return;
    }
    let mut fields = row.split(',').map(str::trim);
    let Some(index) = fields.next() else {
        return;
    };
    let Some(gpu) = host
        .gpus
        .iter_mut()
        .find(|g| g.id.vendor == vendor && g.index == index)
    else {
        return;
    };
    let watts = |s: &str| s.parse::<f32>().ok().filter(|n| n.is_finite() && *n >= 0.);
    gpu.temperature_c = fields.next().and_then(|s| s.parse().ok());
    gpu.power_w = fields.next().and_then(watts);
    gpu.power_limit_w = fields.next().and_then(watts);
    gpu.fan_percent = fields.next().and_then(|s| s.parse().ok());
    gpu.sm_clock_mhz = fields.next().and_then(|s| s.parse().ok());
    gpu.memory_clock_mhz = fields.next().and_then(|s| s.parse().ok());
}

// The physical --query-gpu output has one row per device, including MIG hosts.
fn device(vendor: Vendor, row: &str) -> Option<Gpu> {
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
    gpu.mig_enabled = vendor == Vendor::Nvidia && mode == Some("Enabled");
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
    Some(gpu)
}
