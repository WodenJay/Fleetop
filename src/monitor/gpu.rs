use crate::model::{Gpu, Memory};

pub(super) fn conditions(gpus: &mut [Gpu], row: &str) {
    let mut fields = row.split(',').map(str::trim);
    let Some(index) = fields.next().and_then(|s| s.parse::<u32>().ok()) else {
        return;
    };
    let Some(gpu) = gpus.iter_mut().find(|g| g.index == index) else {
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
pub(super) fn device(row: &str) -> Option<Gpu> {
    let mut fields = row.split(',').map(str::trim);
    Some(Gpu {
        index: fields.next()?.parse().ok()?,
        model: match fields.next()? {
            "" | "N/A" | "[N/A]" | "[Not Supported]" => "—",
            model => model,
        }
        .into(),
        utilization: fields.next()?.parse().ok().filter(|&value| value <= 100),
        memory: Memory {
            used_mib: fields.next()?.parse().ok(),
            total_mib: fields.next()?.parse().ok(),
        },
        mig_enabled: fields.next() == Some("Enabled"),
        ..Default::default()
    })
}
