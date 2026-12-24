use crate::model::{Gpu, Process, Snapshot};
use serde::{Deserialize, Serialize};

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Filter {
    pub search: Option<String>,
    pub model: Option<String>,
}

impl Filter {
    pub fn on<'a>(&'a self, host: &'a Snapshot, display_name: &str) -> Selection<'a> {
        let search = self.search.as_ref().map(|s| s.to_lowercase()).filter(|s| {
            ![host.alias.as_str(), display_name].iter().any(|field| field.to_lowercase().contains(s))
        });
        Selection { host, search, model: self.model.as_ref().map(|s| s.to_lowercase()) }
    }
}

pub struct Selection<'a> {
    host: &'a Snapshot,
    search: Option<String>,
    model: Option<String>,
}

fn hardware(gpu: &Gpu, text: &str) -> bool {
    gpu.model.to_lowercase().contains(text)
        || gpu.id.vendor.device_label(&gpu.index).to_lowercase().contains(text)
}

fn job(process: &Process, text: &str) -> bool {
    [process.user.as_deref(), process.command_text()].into_iter().flatten().any(|s| s.to_lowercase().contains(text))
}

impl Selection<'_> {
    pub fn server(&self) -> bool {
        self.search.is_none() || self.host.gpus.iter().any(|gpu| self.device(gpu))
    }

    pub fn device(&self, gpu: &Gpu) -> bool {
        self.model.as_ref().is_none_or(|model| gpu.model.to_lowercase().contains(model))
            && self.search.as_deref().is_none_or(|text| {
                hardware(gpu, text) || self.host.processes.iter().flatten().any(|p| {
                    p.devices.iter().any(|d| d.id == gpu.id) && job(p, text)
                })
            })
    }

    pub fn process(&self, process: &Process) -> bool {
        self.search.as_deref().is_none_or(|text| {
            job(process, text) || self.host.gpus.iter().any(|gpu| {
                process.devices.iter().any(|d| d.id == gpu.id) && hardware(gpu, text)
            })
        })
    }
}
