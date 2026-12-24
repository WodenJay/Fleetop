use crate::model::{Snapshot, Vendor};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Counts {
    #[serde(rename = "total")]
    pub devices: usize,
    pub free: usize,
    pub mine: usize,
}

#[derive(Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Totals {
    pub online: usize,
    pub vendors: std::collections::BTreeMap<Vendor, Counts>,
    pub unreachable: usize,
}

impl Totals {
    pub(crate) fn observe_at(&mut self, host: &Snapshot, now: time::OffsetDateTime) {
        if host.live_at(now) {
            self.online += 1;
            self.count_devices(host);
        } else if host.failure.is_some() {
            self.unreachable += 1;
        }
    }

    pub fn observe_devices(&mut self, host: &Snapshot) {
        if host.live() {
            self.count_devices(host);
        }
    }

    fn count_devices(&mut self, host: &Snapshot) {
        for gpu in &host.gpus {
            let group = self.vendors.entry(gpu.id.vendor).or_default();
            group.devices += 1;
            group.free += usize::from(gpu.idle());
            group.mine += usize::from(gpu.used_by(&host.ssh_user));
        }
    }

    pub fn nvidia_only(&self) -> bool {
        self.vendors.keys().all(|v| *v == Vendor::Nvidia)
    }

    pub fn nvidia(&self) -> Counts {
        self.vendors
            .get(&Vendor::Nvidia)
            .copied()
            .unwrap_or_default()
    }
}

pub fn totals<'a>(hosts: impl Iterator<Item = &'a Snapshot>) -> Totals {
    totals_at(hosts, time::OffsetDateTime::now_utc())
}

pub(crate) fn totals_at<'a>(
    hosts: impl Iterator<Item = &'a Snapshot>,
    now: time::OffsetDateTime,
) -> Totals {
    let mut counts = Totals::default();
    for host in hosts {
        counts.observe_at(host, now);
    }
    counts
}

pub fn available_gpus<'a>(hosts: impl IntoIterator<Item = &'a Snapshot>) -> Option<String> {
    let hosts: Vec<_> = hosts
        .into_iter()
        .filter(|h| h.live() && h.gpus.iter().any(|g| g.idle()))
        .collect();
    let qualified = hosts.iter().any(|h| h.vendor_labels());
    let parts: Vec<_> = hosts
        .into_iter()
        .map(|host| {
            let idle: Vec<_> = host
                .gpus
                .iter()
                .filter(|gpu| gpu.idle())
                .map(|gpu| {
                    if qualified {
                        gpu.id.vendor.device_label(&gpu.index)
                    } else {
                        gpu.index.clone()
                    }
                })
                .collect();
            if qualified {
                format!("{}: {}", host.alias, idle.join(", "))
            } else {
                format!("{}: GPU{}", host.alias, idle.join(" "))
            }
        })
        .collect();
    (!parts.is_empty()).then(|| {
        if qualified {
            format!("Available accelerators: {}", parts.join("; "))
        } else {
            format!("Available GPU: {}", parts.join(", "))
        }
    })
}
