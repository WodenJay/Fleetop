use super::{Server, Status};
use crate::model::{Diagnostic, Gpu, Memory, Occupancy, Snapshot, Vendor};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize)]
pub struct Device {
    pub vendor: Vendor,
    pub id: String,
    pub model: String,
    pub occupancy: Occupancy,
    pub utilization_percent: Option<u8>,
    pub memory: Memory,
    pub mine: bool,
}

#[derive(Serialize, Deserialize)]
pub struct DeviceUser {
    pub memory_mib: Option<u64>,
    pub memory_complete: bool,
    pub oldest_process_seconds: Option<u64>,
}

#[derive(Serialize, Deserialize)]
pub struct DeviceDetails {
    pub processes_complete: bool,
    pub users_complete: bool,
    pub users: Option<BTreeMap<String, DeviceUser>>,
    pub ignored_process_count: usize,
    pub unattributed_mib: Option<u64>,
    pub temperature_c: Option<i32>,
    pub power_w: Option<f32>,
    pub power_limit_w: Option<f32>,
    pub fan_percent: Option<u8>,
    pub compute_clock_mhz: Option<u32>,
    pub memory_clock_mhz: Option<u32>,
    pub mig_enabled: Option<bool>,
    pub diagnostics: Vec<Diagnostic>,
}

impl DeviceDetails {
    fn new(host: &Snapshot, gpu: &Gpu) -> Self {
        let on_device = |p: &&crate::model::Process| p.devices.iter().any(|d| d.id == gpu.id);
        let users = (gpu.processes_complete || gpu.has_jobs).then(|| {
            gpu.allocations
                .iter()
                .map(|a| {
                    let memory_complete = gpu.processes_complete
                        && a.mib.is_some()
                        && host
                            .processes
                            .iter()
                            .flatten()
                            .filter(|p| p.user.as_ref() == Some(&a.user))
                            .flat_map(|p| &p.devices)
                            .filter(|d| d.id == gpu.id)
                            .all(|d| d.mib.is_some());
                    (
                        a.user.clone(),
                        DeviceUser {
                            memory_mib: a.mib,
                            memory_complete,
                            oldest_process_seconds: host.oldest_runtime_secs(&gpu.id, &a.user),
                        },
                    )
                })
                .collect()
        });
        Self {
            users,
            processes_complete: gpu.processes_complete,
            users_complete: gpu.processes_complete
                && host
                    .processes
                    .iter()
                    .flatten()
                    .filter(on_device)
                    .all(|p| p.user.is_some()),
            ignored_process_count: host.ignored_processes.iter().filter(on_device).count(),
            unattributed_mib: gpu.unattributed_mib(),
            temperature_c: gpu.temperature_c,
            power_w: gpu.power_w,
            power_limit_w: gpu.power_limit_w,
            fan_percent: gpu.fan_percent,
            compute_clock_mhz: gpu.sm_clock_mhz,
            memory_clock_mhz: gpu.memory_clock_mhz,
            mig_enabled: gpu.mig_known.then_some(gpu.mig_enabled),
            diagnostics: host
                .diagnostics
                .iter()
                .filter(|d| {
                    d.vendor == gpu.id.vendor && d.index.as_ref().is_none_or(|i| i == &gpu.index)
                })
                .cloned()
                .collect(),
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct DeviceData {
    #[serde(default)]
    ssh_user: String,
    qualified: bool,
    diagnostics: Vec<Diagnostic>,
    details: Vec<DeviceDetails>,
}

impl DeviceData {
    pub(super) fn collect(
        host: &Snapshot,
        devices: Vec<&Gpu>,
        selection: &crate::filter::Selection,
    ) -> (Vec<Device>, Self) {
        // The wire format keeps rows and details in parallel arrays.
        let (rows, details) = devices
            .into_iter()
            .map(|gpu| {
                let row = Device {
                    vendor: gpu.id.vendor,
                    id: gpu.index.clone(),
                    model: gpu.model.clone(),
                    occupancy: gpu.occupancy(),
                    utilization_percent: gpu.utilization,
                    memory: gpu.memory.clone(),
                    mine: gpu.used_by(&host.ssh_user),
                };
                (row, DeviceDetails::new(host, gpu))
            })
            .unzip();
        (
            rows,
            Self {
                ssh_user: host.ssh_user.clone(),
                qualified: host.vendor_labels(),
                diagnostics: host
                    .diagnostics
                    .iter()
                    .filter(|d| selection.vendor(d.vendor))
                    .cloned()
                    .collect(),
                details,
            },
        )
    }
}

impl Status {
    pub(crate) fn vendor_labels(&self, alias: &str) -> bool {
        self.device_data.get(alias).is_some_and(|d| d.qualified)
    }

    pub fn ssh_user(&self, alias: &str) -> Option<&str> {
        self.device_data
            .get(alias)
            .map(|data| data.ssh_user.as_str())
            .filter(|s| !s.is_empty())
    }

    pub fn device_details(&self, alias: &str) -> &[DeviceDetails] {
        self.device_data
            .get(alias)
            .map_or(&[], |data| &data.details)
    }

    pub fn device_diagnostics(&self, alias: &str) -> &[Diagnostic] {
        self.device_data
            .get(alias)
            .map_or(&[], |data| &data.diagnostics)
    }

    pub fn devices(&self) -> impl Iterator<Item = (&Server, &Device, &DeviceDetails)> {
        self.servers.iter().flat_map(|s| {
            let details = self
                .device_data
                .get(&s.alias)
                .into_iter()
                .flat_map(|data| &data.details);
            s.devices
                .iter()
                .zip(details)
                .map(move |(d, details)| (s, d, details))
        })
    }
}
