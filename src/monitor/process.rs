use crate::model::{Allocation, DeviceId, DeviceUsage, Gpu, Process, Snapshot, Vendor};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Rows {
    complete: BTreeSet<DeviceId>,
    malformed: BTreeSet<Vendor>,
    jobs: BTreeMap<u32, Process>,
}

impl Rows {
    pub(super) fn read(&mut self, gpus: &[Gpu], vendor: Option<Vendor>, line: &str) {
        let device = |vendor, index: &str| {
            gpus.iter().find(|g| {
                g.id.vendor == vendor
                    && (g.index == index || (vendor == Vendor::Nvidia && g.id.physical == index))
            })
        };
        let fields: Vec<_> = line.split_ascii_whitespace().collect();
        // ps and args describe PIDs across all sources, even after an unknown source.
        match (vendor, fields.as_slice()) {
            (Some(vendor), ["gpu", index]) => {
                if let Some(gpu) = device(vendor, index) {
                    self.complete.insert(gpu.id.clone());
                }
            }
            (Some(vendor), ["job", index, pid, mib]) => {
                let (Some(gpu), Some(pid)) = (
                    device(vendor, index),
                    pid.parse().ok().filter(|pid| *pid != 0),
                ) else {
                    self.malformed.insert(vendor);
                    return;
                };
                let job = self.jobs.entry(pid).or_insert_with(|| Process {
                    pid,
                    ..Default::default()
                });
                // Multiple MIG instances can belong to one PID on one device.
                let mib = mib.parse().ok();
                if let Some(device) = job.devices.iter_mut().find(|d| d.id == gpu.id) {
                    if gpu.mig_enabled {
                        device.mib = device.mib.zip(mib).and_then(|(a, b)| a.checked_add(b));
                    } else if device.mib != mib {
                        device.mib = None;
                    }
                } else {
                    job.devices.push(DeviceUsage {
                        id: gpu.id.clone(),
                        index: gpu.index.clone(),
                        mib,
                    });
                }
            }
            (_, ["ps", pid, user, cpu, elapsed]) if let Some(job) = self.job(pid) => {
                job.user = Some(user.to_string());
                job.cpu_percent = cpu.parse().ok();
                job.runtime_secs = elapsed.parse().ok();
            }
            (_, ["args", pid, ticks, rest @ ..]) if let Some(job) = self.job(pid) => {
                job.start_ticks = ticks.parse().ok();
                job.command = rest.first().and_then(|hex| command(hex));
            }
            (_, [] | ["ps" | "args", ..]) | (None, _) => {}
            (Some(vendor), _) => {
                self.malformed.insert(vendor);
            }
        }
    }

    fn job(&mut self, pid: &str) -> Option<&mut Process> {
        self.jobs.get_mut(&pid.parse::<u32>().ok()?)
    }

    pub(super) fn apply(&mut self, host: &mut Snapshot) {
        for vendor in &self.malformed {
            self.complete.retain(|id| id.vendor != *vendor);
            if !host.vendor_errors.contains(vendor) {
                host.vendor_errors.push(*vendor);
            }
        }
        for gpu in &mut host.gpus {
            let mut users = BTreeMap::<String, Option<u64>>::new();
            gpu.processes_complete = self.complete.contains(&gpu.id);
            let mut empty = gpu.processes_complete;
            for job in self.jobs.values() {
                for device in job.devices.iter().filter(|d| d.id == gpu.id) {
                    empty = false;
                    if let Some(user) = &job.user {
                        let known = users.entry(user.clone()).or_default();
                        if let Some(mib) = device.mib {
                            *known = Some(known.unwrap_or_default().saturating_add(mib));
                        }
                    }
                }
            }
            if !users.is_empty() || empty {
                gpu.allocations = Some(
                    users
                        .into_iter()
                        .map(|(user, mib)| Allocation { user, mib })
                        .collect(),
                );
            }
        }
        if !self.jobs.is_empty()
            || (!host.gpus.is_empty() && host.gpus.iter().all(|g| g.processes_complete))
        {
            host.processes = Some(std::mem::take(&mut self.jobs).into_values().collect());
        }
    }
}

fn command(hex: &str) -> Option<String> {
    let (pairs, []) = hex.as_bytes().as_chunks::<2>() else {
        return None;
    };
    let mut bytes = Vec::with_capacity(pairs.len());
    for pair in pairs {
        let byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
        bytes.push(if byte.is_ascii_control() { b' ' } else { byte });
    }
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_end();
    (!text.is_empty()).then(|| text.to_owned())
}
