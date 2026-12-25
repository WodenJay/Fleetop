use crate::model::{Allocation, Gpu, Occupancy, Snapshot};
use std::{collections::HashMap, time::Instant};

pub(super) struct GpuDisplay<'a> {
    pub occupancy: Occupancy,
    pub frame: &'a Gpu,
    pub observed: &'a Gpu,
    pub owners: &'a [Allocation],
    pub host: &'a Snapshot,
    pub users: &'a super::metrics::UserColors,
    pub mine: bool,
    pub fallback: Option<&'static str>,
}

impl<'a> GpuDisplay<'a> {
    fn new(
        frame: &'a Gpu,
        gpu: &'a Gpu,
        host: &'a Snapshot,
        users: &'a super::metrics::UserColors,
        occupancy: Occupancy,
    ) -> Self {
        let owners = gpu.allocations.as_slice();
        let fallback = owners.is_empty().then_some(match occupancy {
            Occupancy::Free => "Idle",
            Occupancy::Taken if host.vendor_labels() => "Busy",
            Occupancy::Taken => "Unknown",
            Occupancy::Unknown if host.vendor_labels() => "Unknown",
            Occupancy::Unknown => "—",
        });
        Self {
            frame,
            observed: gpu,
            owners,
            host,
            users,
            mine: gpu.used_by(&host.ssh_user),
            occupancy,
            fallback,
        }
    }
}

#[derive(Default)]
pub(crate) struct Motion {
    pub(super) reorder: super::dashboard::Reorder,
    pub(super) tile: Option<super::TileTransition>,
    pub(super) restore_hover: bool,
    pub(super) search: f32,
    pub(super) search_frame: Option<Instant>,
    hosts: HashMap<String, Transition>,
    pub(crate) switched: Option<Instant>,
    pub(super) note_saved: Option<(String, Instant)>,
    pub(super) users: super::metrics::UserColors,
    pub(super) fold: Option<super::dashboard::Fold>,
}

struct Transition {
    from: Frame,
    shown: Frame,
    opacity: f32,
    started: Instant,
}

#[derive(Default)]
struct Frame {
    metrics: Snapshot,
    // Interpolated readings must never change the previous observation's occupancy.
    occupancy: Vec<Occupancy>,
}

impl Frame {
    fn capture(host: &Snapshot) -> Self {
        Self {
            metrics: metrics(host),
            occupancy: host.gpus.iter().map(Gpu::occupancy).collect(),
        }
    }
}

// Only copy display metrics on sample arrival. Status, search, totals and process
// sorting always read the observation, never an intermediate animation frame.
fn metrics(host: &Snapshot) -> Snapshot {
    Snapshot {
        last_seen: host.last_seen,
        destination: host.destination,
        ssh_user: host.ssh_user.clone(),
        cpu_percent: host.cpu_percent,
        cpu: crate::model::Cpu {
            logical: host.cpu.logical.clone(),
            ..Default::default()
        },
        load: host.load,
        ram: host.ram.clone(),
        gpus: host
            .gpus
            .iter()
            .map(|gpu| Gpu {
                id: gpu.id.clone(),
                index: gpu.index.clone(),
                model: gpu.model.clone(),
                memory: gpu.memory.clone(),
                allocations: gpu.allocations.clone(),
                utilization_history: Vec::new(),
                memory_history: Vec::new(),
                ..*gpu
            })
            .collect(),
        ..Default::default()
    }
}

impl Motion {
    pub(super) fn switch_remaining(&self) -> Option<f32> {
        let elapsed = self.switched?.elapsed().as_secs_f32() / 0.26;
        (elapsed < 1.).then(|| (1. - elapsed).powi(3))
    }

    pub(super) fn display<'a>(&'a self, host: &'a Snapshot) -> &'a Snapshot {
        self.hosts
            .get(&host.alias)
            .map_or(host, |t| &t.shown.metrics)
    }

    pub(super) fn gpus<'a>(&'a self, host: &'a Snapshot) -> impl Iterator<Item = GpuDisplay<'a>> {
        let shown = self.display(host);
        // Each transition starts in the latest observation's device order. Only
        // numeric readings interpolate; the frame has no process information.
        host.gpus.iter().zip(&shown.gpus).map(move |(gpu, frame)| {
            debug_assert_eq!(gpu.id, frame.id);
            GpuDisplay::new(frame, gpu, host, &self.users, gpu.occupancy())
        })
    }

    pub(super) fn fading<'a>(
        &'a self,
        host: &'a Snapshot,
        view: &GpuDisplay,
    ) -> Option<(GpuDisplay<'a>, f32)> {
        let t = self.hosts.get(&host.alias)?;
        let (old, &before) = t
            .from
            .metrics
            .gpus
            .iter()
            .zip(&t.from.occupancy)
            .find(|(g, _)| g.id == view.frame.id && g.model == view.frame.model)?;
        (matches!(
            (before, view.occupancy),
            (Occupancy::Taken, Occupancy::Free) | (Occupancy::Free, Occupancy::Taken)
        ))
        .then(|| {
            (
                GpuDisplay::new(old, old, host, &self.users, before),
                t.opacity,
            )
        })
    }

    pub(crate) fn invalidate(&mut self, alias: &str) {
        self.hosts.remove(alias);
    }

    pub(crate) fn retain_visible(&mut self, layout: &crate::settings::Layout) {
        self.hosts.retain(|alias, _| !layout.hidden.contains(alias));
    }

    pub(super) fn update(&mut self, host: &Snapshot, now: Instant) -> bool {
        if !host.live() {
            self.hosts.remove(&host.alias);
            return false;
        }
        let Some(t) = self
            .hosts
            .get_mut(&host.alias)
            .filter(|t| t.shown.metrics.destination == host.destination)
        else {
            self.hosts.insert(
                host.alias.clone(),
                Transition {
                    from: Frame::default(),
                    shown: Frame::capture(host),
                    opacity: 0.,
                    started: now,
                },
            );
            return false;
        };
        // A timestamp alone cannot distinguish two device lists after a clock reset.
        if host.last_seen != t.shown.metrics.last_seen
            || host.gpus.iter().map(|g| (&g.id, &g.index, &g.model)).ne(t
                .shown
                .metrics
                .gpus
                .iter()
                .map(|g| (&g.id, &g.index, &g.model)))
        {
            t.from = std::mem::replace(&mut t.shown, Frame::capture(host));
            t.started = now;
        }
        if t.from.metrics.last_seen.is_none() {
            return false;
        }
        let elapsed = now.duration_since(t.started).as_secs_f64() / 0.7;
        if elapsed >= 1. {
            t.shown.metrics = metrics(host);
            t.from = Frame::default();
            return false;
        }
        let k = 1. - (1. - elapsed).powi(3);
        t.opacity = (1. - k) as f32;
        let mix = |a: f64, b: f64| a + (b - a) * k;
        let percent = |a: Option<u8>, b: Option<u8>| {
            a.zip(b)
                .map(|(a, b)| mix(a.into(), b.into()).round() as u8)
                .or(b)
        };
        let mib = |a: u64, b: u64| mix(a as f64, b as f64).round() as u64;
        let shown = &mut t.shown.metrics;
        let old = &t.from.metrics;
        shown.cpu_percent = percent(old.cpu_percent, host.cpu_percent);
        for (cell, target) in shown.cpu.logical.iter_mut().zip(&host.cpu.logical) {
            if let Ok(i) = old
                .cpu
                .logical
                .binary_search_by_key(&target.id, |cpu| cpu.id)
            {
                cell.percent = percent(old.cpu.logical[i].percent, target.percent);
            }
        }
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
                .find(|g| g.id == gpu.id && g.model == gpu.model)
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
            interpolate_memory(frame, prev, gpu, mib);
        }
        true
    }
}

// Interpolate segments rather than totals so rounding cannot create Unknown usage.
// Changes in ownership or visibility take effect immediately.
fn interpolate_memory(frame: &mut Gpu, from: &Gpu, to: &Gpu, mix: impl Fn(u64, u64) -> u64) {
    let (before, after, owners) = (&from.allocations, &to.allocations, &mut frame.allocations);
    if before
        .iter()
        .map(|a| (&a.user, a.mib.is_some()))
        .eq(after.iter().map(|a| (&a.user, a.mib.is_some())))
        && let Some((a, b)) = from.unattributed_mib().zip(to.unattributed_mib())
        && (a == 0) == (b == 0)
    {
        for ((a, b), owner) in before.iter().zip(after).zip(owners.iter_mut()) {
            owner.mib = a.mib.zip(b.mib).map(|(a, b)| mix(a, b));
        }
        frame.memory.used_mib = Some(owners.iter().filter_map(|a| a.mib).sum::<u64>() + mix(a, b));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn one_second_ago(mut host: Snapshot) -> Snapshot {
        host.last_seen = host.last_seen.map(|at| at - Duration::from_secs(1));
        host
    }

    #[test]
    fn logical_cpu_heat_interpolates_by_id_without_inventing_missing_readings() {
        use crate::model::LogicalCpu;
        let mut host = one_second_ago(crate::test_support::training());
        host.cpu.logical = vec![
            LogicalCpu {
                id: 1,
                percent: Some(0),
            },
            LogicalCpu {
                id: 3,
                percent: Some(50),
            },
        ];
        let now = Instant::now();
        let mut motion = Motion::default();
        motion.update(&host, now);
        host.last_seen = host.last_seen.map(|t| t + Duration::from_secs(1));
        host.cpu.logical = vec![
            LogicalCpu {
                id: 1,
                percent: Some(100),
            },
            LogicalCpu {
                id: 2,
                percent: Some(0),
            },
            LogicalCpu {
                id: 3,
                percent: None,
            },
        ];
        motion.update(&host, now);
        motion.update(&host, now + Duration::from_millis(350));
        let shown = &motion.display(&host).cpu.logical;
        assert_eq!(
            shown.iter().map(|c| c.percent).collect::<Vec<_>>(),
            [Some(88), Some(0), None]
        );
    }

    #[test]
    fn gpu_charts_borrow_live_history_while_readings_animate() {
        let mut host = Snapshot::default();
        host.observe(one_second_ago(crate::test_support::training()));
        let now = Instant::now();
        let mut motion = Motion::default();
        motion.update(&host, now);
        let mut next = crate::test_support::training();
        next.gpus[0].utilization = Some(40);
        next.gpus.reverse();
        next.last_seen = host.last_seen.map(|at| at + Duration::from_secs(1));
        host.observe(next);
        motion.update(&host, now);
        let gpu = motion.gpus(&host).nth(1).unwrap();
        assert_eq!(gpu.frame.utilization, Some(80));
        assert!(gpu.frame.utilization_history.is_empty());
        assert!(gpu.frame.memory_history.is_empty());
        assert_eq!(gpu.observed.utilization_history[1].value, Some(40.));
        assert_eq!(gpu.observed.memory_history.len(), 2);
    }

    #[test]
    fn overview_fades_from_a_zero_load_job_to_free() {
        let mut host = one_second_ago(crate::test_support::section().hosts.pop().unwrap());
        let now = Instant::now();
        let mut motion = Motion::default();
        motion.update(&host, now);
        assert_eq!(
            motion.gpus(&host).next().unwrap().occupancy,
            Occupancy::Taken
        );
        host.last_seen = host.last_seen.map(|t| t + Duration::from_secs(1));
        host.gpus[0].allocations.clear();
        host.gpus[0].has_jobs = false;
        host.processes = Some(vec![]);
        host.gpus[0].utilization = None;
        motion.update(&host, now);
        motion.update(&host, now + Duration::from_millis(350));
        let view = motion.gpus(&host).next().unwrap();
        assert_eq!(view.occupancy, Occupancy::Free);
        assert_eq!(crate::ui::metrics::percent(view.frame.utilization), "—");
        let (old, opacity) = motion.fading(&host, &view).unwrap();
        assert_eq!(old.occupancy, Occupancy::Taken);
        assert_eq!(old.owners[0].user, "ehansen");
        assert_eq!(opacity, 0.125);
        motion.update(&host, now + Duration::from_millis(700));
        assert!(
            motion
                .fading(&host, &motion.gpus(&host).next().unwrap())
                .is_none()
        );
    }

    #[test]
    fn extra_device_memory_does_not_add_an_owner() {
        let mut host = crate::test_support::training();
        host.gpus[0].memory.used_mib = Some(101);
        let motion = Motion::default();
        let view = motion.gpus(&host).next().unwrap();
        assert_eq!(view.fallback, None);
        assert_eq!(view.owners.len(), 1);
    }

    #[test]
    fn ownership_follows_observations_while_readings_animate() {
        let mut host = one_second_ago(crate::test_support::training());
        let now = Instant::now();
        let mut motion = Motion::default();
        host.gpus[0].memory.used_mib = Some(101);
        motion.update(&host, now);
        assert_eq!(motion.gpus(&host).next().unwrap().fallback, None);

        host.last_seen = host.last_seen.map(|t| t + Duration::from_secs(1));
        host.gpus[0].utilization = Some(0);
        host.gpus[0].allocations.clear();
        host.processes.as_mut().unwrap()[0].user = None;
        host.gpus.reverse();
        motion.update(&host, now);
        motion.update(&host, now + Duration::from_millis(350));
        let view = motion.gpus(&host).nth(1).unwrap();
        assert_eq!(view.frame.index, "0");
        assert_eq!(view.frame.utilization, Some(10));
        assert!(view.owners.is_empty());
        assert_eq!(view.fallback, Some("Unknown"));
        assert_eq!(
            view.frame.memory_by_user().collect::<Vec<_>>(),
            [(None, 101)]
        );

        host.processes = None;
        host.gpus[1].has_jobs = false;
        host.gpus[1].processes_complete = false;
        assert_eq!(motion.gpus(&host).nth(1).unwrap().fallback, Some("—"));
        host.gpus[1].processes_complete = true;
        assert_eq!(motion.gpus(&host).nth(1).unwrap().fallback, Some("Idle"));
        host.gpus[1].utilization = Some(80);
        assert_eq!(motion.gpus(&host).nth(1).unwrap().fallback, Some("Unknown"));
    }

    #[test]
    fn device_order_can_change_at_the_same_timestamp() {
        let mut host = crate::test_support::training();
        let now = Instant::now();
        let mut motion = Motion::default();
        motion.update(&host, now);
        host.gpus.reverse();
        host.gpus[0].allocations[0].user = "sam".into();
        motion.update(&host, now);
        let first = motion.gpus(&host).next().unwrap();
        assert_eq!(first.frame.index, "1");
        assert_eq!(first.owners[0].user, "sam");
        assert_eq!(first.frame.utilization, Some(40));
    }

    #[test]
    fn missing_job_memory_stops_attribution_immediately() {
        let sample = |mib: &str| {
            crate::monitor::sample_frame(
                format!(
                    "@fleetop:gpu
@fleetop:source amd
0, MI250X, 20, 500, 64000
@fleetop:gpu-status 0
@fleetop:process
job 0 42 {mib}
ps 42 lee 20 15
@fleetop:end\n"
                )
                .as_bytes(),
            )
        };
        let mut motion = Motion::default();
        let now = Instant::now();
        let first = one_second_ago(sample("400"));
        motion.update(&first, now);
        let mut next = sample("-");
        next.last_seen = first.last_seen.map(|at| at + Duration::from_secs(1));
        motion.update(&next, now);
        let shown = &motion.display(&next).gpus[0];
        assert!(shown.used_by("lee"));
        assert_eq!(shown.memory_by_user().collect::<Vec<_>>(), [(None, 500)]);
    }

    #[test]
    fn interpolate_used_memory_without_losing_unknown_usage() {
        let mut host = one_second_ago(crate::test_support::training());
        let now = Instant::now();
        let mut motion = Motion::default();
        let gpu = &mut host.gpus[0];
        gpu.allocations[0].mib = Some(100);
        gpu.memory.used_mib = Some(120);
        motion.update(&host, now);
        host.last_seen = host.last_seen.map(|t| t + Duration::from_secs(1));
        host.gpus[0].allocations[0].mib = Some(500);
        host.gpus[0].memory.used_mib = Some(560);
        motion.update(&host, now);
        motion.update(&host, now + Duration::from_millis(350));
        let gpu = &motion.display(&host).gpus[0];
        assert_eq!(gpu.memory.used_mib, Some(505));
        assert_eq!(gpu.memory_by_user().last(), Some((None, 55)));
    }

    #[test]
    fn interpolate_by_device_without_inventing_missing_or_stale_readings() {
        let mut host = one_second_ago(crate::test_support::training());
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
        assert_eq!(frame.gpus[1].utilization, Some(10));
        assert_eq!(frame.gpus[0].utilization, None);
        host.fail("offline".into());
        motion.update(&host, now + Duration::from_millis(400));
        assert_eq!(motion.display(&host).cpu_percent, Some(80));
    }
}
