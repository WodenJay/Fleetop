use crate::model::{Gpu, IgnoreRule, Measurement, Occupancy, Process, Snapshot, Vendor};
use serde::{Deserialize, Serialize};

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Filter {
    pub search: Option<String>,
    pub model: Option<String>,
    pub mine: bool,
    pub user: Option<String>,
    pub vendor: Option<Vendor>,
    pub state: Option<Occupancy>,
    pub min_count: Option<std::num::NonZeroUsize>,
    pub min_memory_mib: Option<u64>,
}

fn contains(text: &str, fields: &[&str]) -> bool {
    fields.iter().any(|s| s.to_lowercase().contains(text))
}

pub fn memory_mib(value: &str) -> Option<u64> {
    let (amount, unit) = value.split_at(value.find(|c: char| !c.is_ascii_digit())?);
    let scale = match unit.to_ascii_lowercase().as_str() {
        "mib" => 1,
        "gib" => 1024,
        _ => return None,
    };
    amount
        .parse::<std::num::NonZeroU64>()
        .ok()?
        .get()
        .checked_mul(scale)
}

pub fn vendor(value: &str) -> Option<Vendor> {
    match value {
        "nvidia" => Some(Vendor::Nvidia),
        "amd" => Some(Vendor::Amd),
        "ascend" => Some(Vendor::Ascend),
        "tpu" => Some(Vendor::Tpu),
        _ => None,
    }
}

impl Filter {
    pub fn inventory(&self, alias: &str, name: &str, group: &str) -> bool {
        self.search
            .as_ref()
            .is_none_or(|s| contains(&s.to_lowercase(), &[alias, name, group]))
    }

    pub fn on<'a>(&'a self, host: &'a Snapshot, display_name: &str) -> Selection<'a> {
        // A name match covers all rows here, but never overrides structured filters.
        let search = self
            .search
            .as_ref()
            .map(|s| s.to_lowercase())
            .filter(|s| !contains(s, &[&host.alias, display_name]));
        Selection {
            filter: self,
            host,
            search,
            user: if self.mine {
                Some(&host.ssh_user)
            } else {
                self.user.as_deref()
            },
            model: self.model.as_ref().map(|s| s.to_lowercase()),
        }
    }
}

pub struct Selection<'a> {
    filter: &'a Filter,
    host: &'a Snapshot,
    user: Option<&'a str>,
    search: Option<String>,
    model: Option<String>,
}

fn hardware(gpu: &Gpu, text: &str) -> bool {
    contains(text, &[&gpu.model, &gpu.id.vendor.device_label(&gpu.index)])
}

fn job(process: &Process, text: &str) -> bool {
    [process.user.as_deref(), process.command_text()]
        .into_iter()
        .flatten()
        .any(|s| s.to_lowercase().contains(text))
}

#[derive(Default)]
pub struct Availability<'a> {
    pub devices: Vec<&'a Gpu>,
    pub has_evidence: bool,
}

impl<'a> Selection<'a> {
    pub fn vendor(&self, vendor: Vendor) -> bool {
        self.filter.vendor.is_none_or(|v| v == vendor)
    }

    pub(crate) fn evidence_failed(&self) -> bool {
        self.host.diagnostics.iter().any(|d| {
            self.vendor(d.vendor)
                && matches!(
                    d.measurement,
                    Measurement::Inventory | Measurement::Processes
                )
                && d.code.is_failure()
        })
    }

    pub fn server(&self) -> bool {
        let devices = &self.host.gpus;
        self.filter
            .vendor
            .is_none_or(|v| devices.iter().any(|g| g.id.vendor == v))
            && self
                .user
                .is_none_or(|user| devices.iter().any(|g| g.used_by(user)))
            && self.search.as_deref().is_none_or(|text| {
                devices.iter().any(|gpu| hardware(gpu, text))
                    || self.host.processes.iter().flatten().any(|p| job(p, text))
            })
    }

    pub fn device(&self, gpu: &Gpu) -> bool {
        self.vendor(gpu.id.vendor)
            && self
                .filter
                .state
                .is_none_or(|state| gpu.occupancy() == state)
            && self.user.is_none_or(|user| gpu.used_by(user))
            && self
                .model
                .as_ref()
                .is_none_or(|model| gpu.model.to_lowercase().contains(model))
            && self.search.as_deref().is_none_or(|text| {
                hardware(gpu, text)
                    || self
                        .host
                        .processes
                        .iter()
                        .flatten()
                        .any(|p| p.devices.iter().any(|d| d.id == gpu.id) && job(p, text))
            })
    }

    fn qualifies(&self, gpu: &Gpu) -> Option<bool> {
        match gpu.occupancy() {
            Occupancy::Unknown => return None,
            Occupancy::Taken => return Some(false),
            Occupancy::Free => {}
        }
        let Some(min) = self.filter.min_memory_mib else {
            return Some(true);
        };
        let remaining = gpu.memory.total_mib?.checked_sub(gpu.memory.used_mib?)?;
        Some(remaining >= min)
    }

    pub fn availability(&self) -> Availability<'a> {
        let mut result = Availability::default();
        for gpu in self.host.gpus.iter().filter(|gpu| self.device(gpu)) {
            // A known non-match is still usable evidence if another vendor failed.
            if let Some(qualifies) = self.qualifies(gpu) {
                result.has_evidence = true;
                if qualifies {
                    result.devices.push(gpu);
                }
            }
        }
        if let Some(min) = self.filter.min_count {
            let mut counts = std::collections::BTreeMap::new();
            for gpu in &result.devices {
                *counts.entry(gpu.id.vendor).or_insert(0) += 1;
            }
            result
                .devices
                .retain(|gpu| counts[&gpu.id.vendor] >= min.get());
        }
        result
    }

    pub fn rule(&self, rule: &IgnoreRule, live: bool) -> bool {
        self.user.is_none_or(|user| user == rule.user)
            && ((self.filter.vendor.is_none()
                && self
                    .search
                    .as_ref()
                    .is_none_or(|text| contains(text, &[&rule.user, &rule.program])))
                || (live
                    && self
                        .host
                        .ignored_processes
                        .iter()
                        .any(|p| rule.matches(p) && self.process(p))))
    }

    pub fn process(&self, process: &Process) -> bool {
        self.user
            .is_none_or(|user| process.user.as_deref() == Some(user))
            && self
                .filter
                .vendor
                .is_none_or(|v| process.devices.iter().any(|d| d.id.vendor == v))
            && self.search.as_deref().is_none_or(|text| {
                job(process, text)
                    || self.host.gpus.iter().any(|gpu| {
                        process.devices.iter().any(|d| d.id == gpu.id) && hardware(gpu, text)
                    })
            })
    }
}
