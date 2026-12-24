use crate::model::{Allocation, DeviceId, DeviceUsage, Gpu, Process, Snapshot, Vendor};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Rows {
    complete: BTreeSet<DeviceId>,
    jobs: BTreeMap<u32, Process>,
}

impl Rows {
    pub(super) fn read(&mut self, gpus: &[Gpu], vendor: Vendor, line: &str) {
        let device = |index: &str| {
            gpus.iter()
                .find(|g| g.id.vendor == vendor && g.index == index)
        };
        let fields: Vec<_> = line.split_ascii_whitespace().collect();
        match fields.as_slice() {
            ["gpu", index] => {
                if let Some(gpu) = device(index) {
                    self.complete.insert(gpu.id.clone());
                }
            }
            ["job", index, pid, mib] => {
                let (Some(gpu), Ok(pid)) = (device(index), pid.parse()) else {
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
            ["ps", pid, user, cpu, elapsed] if let Some(job) = self.job(pid) => {
                job.user = Some(user.to_string());
                job.cpu_percent = cpu.parse().ok();
                job.runtime_secs = elapsed.parse().ok();
            }
            ["args", pid, ticks, rest @ ..] if let Some(job) = self.job(pid) => {
                job.start_ticks = ticks.parse().ok();
                job.command = rest.first().and_then(|hex| command(hex));
            }
            _ => {}
        }
    }

    fn job(&mut self, pid: &str) -> Option<&mut Process> {
        self.jobs.get_mut(&pid.parse::<u32>().ok()?)
    }

    pub(super) fn apply(&mut self, host: &mut Snapshot) {
        self.jobs.retain(|_, job| {
            job.devices
                .retain(|d| host.gpus.iter().any(|g| g.id == d.id));
            !job.devices.is_empty()
        });
        for gpu in &mut host.gpus {
            let mut users = BTreeMap::<String, u64>::new();
            let mut empty = self.complete.contains(&gpu.id);
            for job in self.jobs.values() {
                for device in job.devices.iter().filter(|d| d.id == gpu.id) {
                    empty = false;
                    if let Some(user) = &job.user {
                        *users.entry(user.clone()).or_default() += device.mib.unwrap_or_default();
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
            || (!host.gpus.is_empty() && host.gpus.iter().all(|g| self.complete.contains(&g.id)))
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
