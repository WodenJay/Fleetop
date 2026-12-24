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

#[derive(serde::Serialize)]
pub struct FreeServer<'a> {
    pub alias: &'a str,
    pub vendors: std::collections::BTreeMap<Vendor, Vec<&'a str>>,
    #[serde(skip)]
    qualified: bool,
}

impl<'a> FreeServer<'a> {
    fn new(
        alias: &'a str,
        qualified: bool,
        devices: impl Iterator<Item = (Vendor, &'a str)>,
    ) -> Option<Self> {
        let mut vendors = std::collections::BTreeMap::<_, Vec<_>>::new();
        for (vendor, id) in devices {
            vendors.entry(vendor).or_default().push(id);
        }
        (!vendors.is_empty()).then_some(Self {
            alias,
            vendors,
            qualified,
        })
    }
}

impl crate::daemon::Status {
    pub fn free_devices(&self) -> Vec<FreeServer<'_>> {
        self.servers
            .iter()
            .filter_map(|s| {
                let qualified = s.devices.iter().any(|d| d.vendor != Vendor::Nvidia)
                    || self
                        .device_diagnostics(&s.alias)
                        .iter()
                        .any(|d| d.vendor != Vendor::Nvidia && d.code.is_failure());
                FreeServer::new(
                    &s.alias,
                    qualified,
                    s.devices
                        .iter()
                        .filter(|d| d.occupancy == crate::model::Occupancy::Free)
                        .map(|d| (d.vendor, d.id.as_str())),
                )
            })
            .collect()
    }
}

pub fn available_gpus<'a>(hosts: impl IntoIterator<Item = &'a Snapshot>) -> Option<String> {
    let hosts: Vec<_> = hosts
        .into_iter()
        .filter(|h| h.live())
        .filter_map(|h| {
            FreeServer::new(
                &h.alias,
                h.vendor_labels(),
                h.gpus
                    .iter()
                    .filter(|g| g.idle())
                    .map(|g| (g.id.vendor, g.index.as_str())),
            )
        })
        .collect();
    share_text(&hosts)
}

pub fn share_text(hosts: &[FreeServer]) -> Option<String> {
    let qualified = hosts.iter().any(|h| h.qualified);
    let parts: Vec<_> = hosts
        .iter()
        .map(|host| {
            let idle: Vec<_> = host
                .vendors
                .iter()
                .flat_map(|(vendor, ids)| {
                    ids.iter().map(move |id| {
                        if qualified {
                            vendor.device_label(id)
                        } else {
                            (*id).to_owned()
                        }
                    })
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
