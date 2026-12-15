use crate::model::{Gpu, Memory};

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
