use crate::model::{
    Cause, DeviceId, DeviceUsage, Measurement, Process, ProcessCommand, Snapshot, Vendor,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Rows {
    complete: BTreeSet<DeviceId>,
    jobs: BTreeMap<u32, Process>,
    ambiguous: BTreeSet<u32>,
}

impl Rows {
    pub(super) fn read(&mut self, host: &mut Snapshot, vendor: Option<Vendor>, line: &str) {
        let gpus = &host.gpus;
        let device = |vendor, index: &str| {
            gpus.iter().find(|g| {
                g.id.vendor == vendor
                    && (g.index == index || (vendor == Vendor::Nvidia && g.id.physical == index))
            })
        };
        let fields: Vec<_> = line.split_ascii_whitespace().collect();
        // ps and args describe PIDs across all sources, even after an unknown source.
        match (vendor, fields.as_slice()) {
            (Some(vendor), ["query-failed", reason @ ..]) => {
                let index = reason
                    .get(1)
                    .and_then(|id| device(vendor, id))
                    .map(|gpu| gpu.index.clone());
                host.report(
                    vendor,
                    index,
                    Measurement::Processes,
                    super::gpu::cause(reason.first().copied().unwrap_or("")),
                );
            }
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
                    let index = device(vendor, index).map(|gpu| gpu.index.clone());
                    host.report(vendor, index, Measurement::Processes, Cause::Malformed);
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
                if job.user.as_deref().is_some_and(|old| old != *user) {
                    let pid = job.pid;
                    self.ambiguous.insert(pid);
                    return;
                }
                job.user = Some(user.to_string());
                job.cpu_percent = cpu.parse().ok();
                job.runtime_secs = elapsed.parse().ok();
            }
            (_, ["args", pid, ticks, rest @ ..]) if let Some(job) = self.job(pid) => {
                let start = ticks.parse().ok();
                let command = rest.first().and_then(|hex| command(hex));
                if (job.start_ticks.is_some() && job.start_ticks != start)
                    || job
                        .command
                        .as_ref()
                        .is_some_and(|old| command.as_ref().is_none_or(|new| old.hash != new.hash))
                {
                    let pid = job.pid;
                    self.ambiguous.insert(pid);
                    return;
                }
                job.start_ticks = start;
                job.command = command;
            }
            (_, [] | ["ps" | "args" | "digest", ..]) | (None, _) => {}
            (Some(vendor), _) => {
                host.report(vendor, None, Measurement::Processes, Cause::Malformed);
            }
        }
    }

    fn job(&mut self, pid: &str) -> Option<&mut Process> {
        self.jobs.get_mut(&pid.parse::<u32>().ok()?)
    }

    pub(super) fn apply(&mut self, host: &mut Snapshot) {
        // Conflicting records for a PID cannot establish which process used the device.
        for pid in &self.ambiguous {
            if let Some(job) = self.jobs.get_mut(pid) {
                *job = Process {
                    pid: *pid,
                    devices: std::mem::take(&mut job.devices),
                    ..Default::default()
                };
            }
        }
        for i in 0..host.gpus.len() {
            let gpu = &mut host.gpus[i];
            let failed = host.diagnostics.iter().any(|d| {
                d.vendor == gpu.id.vendor
                    && d.measurement == Measurement::Processes
                    && d.code.is_failure()
                    && d.index.as_ref().is_none_or(|index| *index == gpu.index)
            });
            gpu.processes_complete = !failed && self.complete.contains(&gpu.id);
            if !gpu.processes_complete && !failed {
                let vendor = gpu.id.vendor;
                let index = gpu.index.clone();
                host.report(
                    vendor,
                    Some(index),
                    Measurement::Processes,
                    Cause::Incomplete,
                );
            }
        }
        if !self.jobs.is_empty()
            || (!host.inventory_failed()
                && !host.gpus.is_empty()
                && host.gpus.iter().all(|g| g.processes_complete))
        {
            host.processes = Some(std::mem::take(&mut self.jobs).into_values().collect());
            host.refresh_allocations();
        }
    }
}

fn command(hex: &str) -> Option<ProcessCommand> {
    let (pairs, []) = hex.as_bytes().as_chunks::<2>() else {
        return None;
    };
    let mut bytes = Vec::with_capacity(pairs.len());
    for pair in pairs {
        let byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
        bytes.push(byte);
    }
    // Hash argv before display formatting loses argument boundaries and invalid UTF-8.
    let hash = ring::digest::digest(&ring::digest::SHA256, &bytes);
    // A rewritten process title can include arguments in argv[0]. Never
    // persist a basename from a path embedded in an ambiguous title.
    let argv0 = bytes.split(|b| *b == 0).next()?;
    let program = std::str::from_utf8(argv0)
        .ok()
        .filter(|s| !s.contains(|c: char| c.is_whitespace() || c.is_control()))
        .and_then(|s| s.rsplit('/').next())
        .filter(|name| !name.is_empty())
        .map(str::to_owned);
    for byte in &mut bytes {
        if byte.is_ascii_control() {
            *byte = b' ';
        }
    }
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_end();
    (!text.is_empty()).then(|| ProcessCommand {
        text: text.to_owned(),
        program,
        hash: hash.as_ref().try_into().unwrap(),
    })
}
