use crate::model::{CpuProcess, LogicalCpu, Snapshot};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct System {
    counters: Counters,
    total_kib: Option<u64>,
    available_kib: Option<u64>,
}

#[derive(Default)]
pub(super) struct Counters {
    ticks: Option<Ticks>,
    logical: BTreeMap<u32, Ticks>,
    clock: Option<f64>,
    tasks: BTreeMap<u32, (u64, u64)>,
}

struct Ticks {
    total: u64,
    idle: u64,
}

impl Ticks {
    fn parse(mut fields: std::str::SplitWhitespace<'_>) -> Option<Self> {
        let mut compact = fields.clone();
        if let (Some(total), Some(idle), None) = (compact.next(), compact.next(), compact.next()) {
            return Some(Self {
                total: total.parse().ok()?,
                idle: idle.parse().ok()?,
            });
        }
        // guest and guest_nice are already included in user and nice.
        let mut counters = [0u64; 8];
        for value in &mut counters {
            *value = fields.next()?.parse().ok()?;
        }
        Some(Self {
            idle: counters[3].checked_add(counters[4])?,
            total: counters.into_iter().try_fold(0u64, u64::checked_add)?,
        })
    }

    fn percent(&self, previous: &Self) -> Option<f64> {
        let total = self.total.checked_sub(previous.total)?;
        let idle = self.idle.checked_sub(previous.idle)?;
        let busy = total.checked_sub(idle)?;
        (total > 0).then_some(100. * busy as f64 / total as f64)
    }
}

impl Counters {
    fn read_task(&mut self, line: &str) -> Option<CpuProcess> {
        let (kind, row) = line.split_once(' ')?;
        let mut fields = row.splitn(if kind == "t" { 5 } else { 6 }, ' ');
        let pid = fields.next()?.parse().ok()?;
        let user = fields.next()?.to_owned();
        let start = fields.next()?.parse().ok()?;
        let user_ticks: u64 = fields.next()?.parse().ok()?;
        let ticks = if kind == "t" {
            user_ticks
        } else {
            user_ticks.checked_add(fields.next()?.parse().ok()?)?
        };
        let program = fields.next()?.to_owned();
        if self.tasks.contains_key(&pid) {
            return None;
        }
        self.tasks.insert(pid, (start, ticks));
        Some(CpuProcess {
            pid,
            start_ticks: start,
            user,
            program,
            percent: None,
        })
    }

    fn rank(&self, host: &mut Snapshot, previous: &Self) {
        let Some(rows) = &mut host.cpu.processes else {
            return;
        };
        let Some((now, last)) = self.clock.zip(previous.clock).filter(|(a, b)| a > b) else {
            return;
        };
        for row in rows.iter_mut() {
            let (start, ticks) = self.tasks[&row.pid];
            // A PID can be recycled between samples. New tasks born during
            // the interval started at zero; older unseen tasks have no baseline.
            let before = match previous.tasks.get(&row.pid) {
                Some(&(old, base)) if old == start => base,
                _ if start as f64 >= last => 0,
                _ => continue,
            };
            let Some(delta) = ticks.checked_sub(before) else {
                continue;
            };
            let cores = (delta as f64 / (now - last)) as f32;
            if !(cores * 100.).is_finite() {
                continue;
            }
            row.percent = Some(cores * 100.);
        }
        rows.sort_by(|a, b| {
            b.percent
                .partial_cmp(&a.percent)
                .unwrap()
                .then(a.pid.cmp(&b.pid))
        });
        host.rank_cpu_users();
    }
}

impl System {
    pub fn read(&mut self, host: &mut Snapshot, line: &str) {
        let mut fields = line.split_whitespace();
        match fields.next() {
            Some("cpu") => self.counters.ticks = Ticks::parse(fields),
            Some("model") => host.cpu.model = line.strip_prefix("model ").map(str::to_owned),
            Some(label)
                if let Some(id) = label.strip_prefix("cpu").and_then(|s| s.parse().ok()) =>
            {
                if let Some(ticks) = Ticks::parse(fields) {
                    self.counters.logical.insert(id, ticks);
                }
            }
            Some("clock") => {
                self.counters.clock = fields
                    .next()
                    .and_then(|s| s.parse::<u32>().ok())
                    .zip(fields.next().and_then(|s| s.parse::<f64>().ok()))
                    .map(|(hz, seconds)| f64::from(hz) * seconds)
                    .filter(|t| t.is_finite() && *t > 0.);
            }
            Some("task" | "t") => {
                if let Some(task) = self.counters.read_task(line) {
                    host.cpu.processes.get_or_insert_default().push(task);
                }
            }
            Some("cores") => {
                host.cores = fields
                    .next()
                    .and_then(|s| s.parse().ok())
                    .filter(|&n| n > 0)
            }
            Some("load") => {
                host.load = fields
                    .next()
                    .and_then(|s| s.parse::<f32>().ok())
                    .filter(|n| n.is_finite() && *n >= 0.)
            }
            Some("uptime") => {
                host.uptime_secs = fields
                    .next()
                    .and_then(|s| s.split('.').next()?.parse().ok())
            }
            Some("MemTotal:") => self.total_kib = fields.next().and_then(|s| s.parse().ok()),
            Some("MemAvailable:") => {
                self.available_kib = fields.next().and_then(|s| s.parse().ok())
            }
            Some("users") => host.logged_in = Some(fields.map(str::to_owned).collect()),
            _ => {}
        }
    }

    pub fn finish(&mut self, host: &mut Snapshot, previous: &mut Counters) {
        let sample = std::mem::take(self);
        if let Some(total) = sample.total_kib.filter(|&n| n > 0) {
            host.ram.total_mib = Some(total / 1024);
            host.ram.used_mib = sample
                .available_kib
                .and_then(|n| total.checked_sub(n))
                .map(|n| n / 1024);
        }
        let current = sample.counters;
        if !current.logical.is_empty() {
            host.cores = Some(current.logical.len() as u32);
        }
        host.cpu.cores = host.cores;
        if let (Some(now), Some(last)) = (&current.ticks, &previous.ticks)
            && let Some(percent) = now.percent(last)
        {
            host.cpu_percent = Some(percent.round() as u8);
            host.cpu.used_cores = host.cores.map(|n| (percent * f64::from(n) / 100.) as f32);
        }
        host.cpu.logical = current
            .logical
            .iter()
            .map(|(&id, ticks)| LogicalCpu {
                id,
                percent: previous
                    .logical
                    .get(&id)
                    .and_then(|last| ticks.percent(last))
                    .map(|p| p.round() as u8),
            })
            .collect();
        current.rank(host, previous);
        *previous = current;
    }
}
