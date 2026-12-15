use crate::model::{Allocation, DeviceUsage, Process, Snapshot};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Rows {
    complete: BTreeSet<u32>,
    jobs: BTreeMap<u32, Process>,
}

impl Rows {
    pub(super) fn read(&mut self, line: &str) {
        let fields: Vec<_> = line.split_ascii_whitespace().collect();
        match fields.as_slice() {
            ["gpu", index] => {
                if let Ok(index) = index.parse() {
                    self.complete.insert(index);
                }
            }
            ["job", index, pid, mib] => {
                let (Ok(index), Ok(pid)) = (index.parse(), pid.parse()) else {
                    return;
                };
                let job = self.jobs.entry(pid).or_insert_with(|| Process {
                    pid,
                    ..Default::default()
                });
                // Multiple MIG instances can belong to one PID on one device.
                let mib = mib.parse().ok();
                if let Some(device) = job.devices.iter_mut().find(|d| d.index == index) {
                    device.mib = device.mib.zip(mib).and_then(|(a, b)| a.checked_add(b));
                } else {
                    job.devices.push(DeviceUsage { index, mib });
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
                .retain(|d| host.gpus.iter().any(|g| g.index == d.index));
            !job.devices.is_empty()
        });
        for gpu in &mut host.gpus {
            let mut users = BTreeMap::<String, u64>::new();
            let mut empty = self.complete.contains(&gpu.index);
            for job in self.jobs.values() {
                for device in job.devices.iter().filter(|d| d.index == gpu.index) {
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
            || (!host.gpus.is_empty() && host.gpus.iter().all(|g| self.complete.contains(&g.index)))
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
