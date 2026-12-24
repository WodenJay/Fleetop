use crate::model::Snapshot;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize, Deserialize)]
pub struct Usage {
    pub servers: usize,
    pub devices: usize,
    pub processes: usize,
    pub memory_mib: Option<u64>,
    pub memory_complete: bool,
}

pub fn summarize<'a>(hosts: impl Iterator<Item = &'a Snapshot>) -> BTreeMap<String, Usage> {
    let mut users = BTreeMap::new();
    for host in hosts.filter(|h| h.live()) {
        let mut seen = BTreeSet::new();
        // Allocations already combine jobs per device and reject conflicting memory readings.
        for gpu in &host.gpus {
            for allocation in &gpu.allocations {
                let usage = users.entry(allocation.user.clone()).or_insert(Usage {
                    servers: 0,
                    devices: 0,
                    processes: 0,
                    memory_mib: None,
                    memory_complete: true,
                });
                usage.servers += usize::from(seen.insert(&allocation.user));
                usage.devices += 1;
                usage.memory_complete &= gpu.processes_complete && allocation.mib.is_some();
                if let Some(mib) = allocation.mib {
                    match usage.memory_mib.unwrap_or_default().checked_add(mib) {
                        Some(sum) => usage.memory_mib = Some(sum),
                        None => usage.memory_complete = false,
                    }
                }
            }
        }
        // The collector joins all devices for a PID into one process on this server.
        for job in host.processes.iter().flatten() {
            if let Some(user) = &job.user
                && let Some(usage) = users.get_mut(user)
            {
                usage.processes += 1;
                usage.memory_complete &= job.devices.iter().all(|d| d.mib.is_some());
            }
        }
    }
    users
}
