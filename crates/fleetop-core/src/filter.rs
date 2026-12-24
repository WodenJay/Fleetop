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
}

fn contains(text: &str, fields: &[&str]) -> bool {
    fields.iter().any(|s| s.to_lowercase().contains(text))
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

impl Selection<'_> {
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
