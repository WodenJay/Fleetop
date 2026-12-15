use crate::model::Snapshot;
use std::{collections::HashMap, time::Instant};

#[derive(Default)]
pub(crate) struct Motion(HashMap<String, Transition>);

struct Transition {
    from: Snapshot,
    shown: Snapshot,
    started: Instant,
}

// Only copy display metrics on sample arrival. Status, search, totals and process
// sorting always read the observation, never an intermediate animation frame.
fn metrics(host: &Snapshot) -> Snapshot {
    Snapshot {
        last_seen: host.last_seen,
        ssh_user: host.ssh_user.clone(),
        cpu_percent: host.cpu_percent,
        load: host.load,
        ram: host.ram.clone(),
        gpus: host.gpus.clone(),
        ..Default::default()
    }
}

impl Motion {
    pub(super) fn display<'a>(&'a self, host: &'a Snapshot) -> &'a Snapshot {
        self.0.get(&host.alias).map_or(host, |t| &t.shown)
    }

    pub(super) fn retain_visible(&mut self, sections: &[crate::app::Section]) {
        self.0.retain(|alias, _| {
            sections
                .iter()
                .flat_map(|s| &s.hosts)
                .any(|h| h.alias == *alias)
        });
    }

    pub(super) fn update(&mut self, host: &Snapshot, now: Instant) -> bool {
        if !host.live() {
            self.0.remove(&host.alias);
            return false;
        }
        let Some(t) = self.0.get_mut(&host.alias) else {
            self.0.insert(
                host.alias.clone(),
                Transition {
                    from: Snapshot::default(),
                    shown: metrics(host),
                    started: now,
                },
            );
            return false;
        };
        if host.last_seen != t.shown.last_seen {
            t.from = std::mem::replace(&mut t.shown, metrics(host));
            t.started = now;
        }
        if t.from.last_seen.is_none() {
            return false;
        }
        let elapsed = now.duration_since(t.started).as_secs_f64() / 0.7;
        if elapsed >= 1. {
            t.shown = metrics(host);
            t.from = Snapshot::default();
            return false;
        }
        let k = 1. - (1. - elapsed).powi(3);
        let mix = |a: f64, b: f64| a + (b - a) * k;
        let percent = |a: Option<u8>, b: Option<u8>| {
            a.zip(b)
                .map(|(a, b)| mix(a.into(), b.into()).round() as u8)
                .or(b)
        };
        let mib = |a: u64, b: u64| mix(a as f64, b as f64).round() as u64;
        let shown = &mut t.shown;
        let old = &t.from;
        shown.cpu_percent = percent(old.cpu_percent, host.cpu_percent);
        if let Some((a, b)) = old.load.zip(host.load) {
            shown.load = Some(mix(a.into(), b.into()) as f32);
        }
        if let Some((a, b)) = old.ram.used_mib.zip(host.ram.used_mib) {
            shown.ram.used_mib = Some(mib(a, b));
        }
        for (frame, gpu) in shown.gpus.iter_mut().zip(&host.gpus) {
            let Some(prev) = old
                .gpus
                .iter()
                .find(|g| g.index == gpu.index && g.model == gpu.model)
            else {
                continue;
            };
            if !gpu.idle() {
                frame.utilization = percent(prev.utilization, gpu.utilization);
                if gpu.utilization.is_some_and(|u| u > 0) && frame.idle() {
                    frame.utilization = Some(1);
                }
            }
            frame.fan_percent = percent(prev.fan_percent, gpu.fan_percent);
            if let Some((a, b)) = prev.power_w.zip(gpu.power_w) {
                frame.power_w = Some(mix(a.into(), b.into()) as f32);
            }
            if let Some((a, b)) = prev.temperature_c.zip(gpu.temperature_c) {
                frame.temperature_c = Some(mix(a.into(), b.into()).round() as i32);
            }
            // A changed owner set or attribution gap must appear immediately.
            if let (Some(before), Some(after), Some(owners)) =
                (&prev.allocations, &gpu.allocations, &mut frame.allocations)
                && before
                    .iter()
                    .map(|a| &a.user)
                    .eq(after.iter().map(|a| &a.user))
                && Some(before.iter().map(|a| a.mib).sum()) == prev.memory.used_mib
                && Some(after.iter().map(|a| a.mib).sum()) == gpu.memory.used_mib
            {
                for ((a, b), owner) in before.iter().zip(after).zip(owners.iter_mut()) {
                    owner.mib = mib(a.mib, b.mib);
                }
                frame.memory.used_mib = Some(owners.iter().map(|a| a.mib).sum());
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn interpolate_by_device_without_inventing_missing_or_stale_readings() {
        let mut host = crate::samples::fleet().remove(0).hosts.remove(0);
        host.cpu_percent = Some(0);
        host.gpus[0].utilization = Some(80);
        let now = Instant::now();
        let mut motion = Motion::default();
        motion.update(&host, now);
        host.last_seen = host.last_seen.map(|t| t + Duration::from_secs(1));
        host.cpu_percent = Some(80);
        host.gpus[0].utilization = Some(0);
        host.gpus[1].utilization = None;
        host.gpus.reverse();
        motion.update(&host, now);
        motion.update(&host, now + Duration::from_millis(350));
        let frame = motion.display(&host);
        assert_eq!(frame.cpu_percent, Some(70));
        assert_eq!(frame.gpus[7].utilization, Some(10));
        assert_eq!(frame.gpus[6].utilization, None);
        host.failure = Some(crate::model::Failure::new("offline".into()));
        motion.update(&host, now + Duration::from_millis(400));
        assert_eq!(motion.display(&host).cpu_percent, Some(80));
    }
}
