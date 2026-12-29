use super::{Update, gpu, history::Archive, process, system};
use crate::model::{Snapshot, Vendor};

pub(super) struct Frames<'a> {
    live: Decoder<'a>,
    replay: Replay<'a>,
}

enum Replay<'a> {
    Live,
    History(Box<Archive<'a>>),
    Invalid,
}

impl<'a> Frames<'a> {
    pub(super) fn new(alias: &'a str, user: &'a str) -> Self {
        Self {
            live: Decoder::new(alias, user),
            replay: Replay::Live,
        }
    }

    pub(super) fn read(&mut self, line: String) -> impl Iterator<Item = Update> + use<> {
        let mut batch = None;
        let mut event = None;
        if let Some(ticket) = line
            .strip_prefix("@fleetop:ready ")
            .and_then(|id| time::OffsetDateTime::from_unix_timestamp_nanos(id.parse().ok()?).ok())
        {
            let mut truncated = None;
            if let Replay::History(archive) = std::mem::replace(&mut self.replay, Replay::Live) {
                truncated = archive.truncated;
                batch = archive.finish();
            }
            event = Some(Update::Ready(ticket, truncated));
        } else if !matches!(self.replay, Replay::Invalid)
            && let Some(header) = line.strip_prefix("@fleetop:history")
        {
            // A rejected archive still owns its templates until a valid ready marker.
            self.replay = header
                .strip_prefix(' ')
                .and_then(|header| Archive::new(self.live.alias, self.live.user, header))
                .map_or(Replay::Invalid, |archive| {
                    Replay::History(Box::new(archive))
                });
        } else {
            match &mut self.replay {
                Replay::Live if line == "@fleetop:state" => self.replay = Replay::Invalid,
                Replay::Live => event = self.live.read(&line).map(|s| Update::Sample(Box::new(s))),
                Replay::History(archive) => batch = archive.read(line),
                Replay::Invalid => {}
            }
        }
        batch.into_iter().map(Update::History).chain(event)
    }
}

pub(super) struct Decoder<'a> {
    alias: &'a str,
    user: &'a str,
    current: Option<Frame>,
    slots: Option<Vec<bool>>,
    previous: system::Counters,
    timing: Timing,
    trends: Vec<Snapshot>,
}

#[derive(Default)]
enum Timing {
    #[default]
    Live,
    Deferred(time::OffsetDateTime),
    Trend(time::OffsetDateTime),
    Invalid,
}

// Anchor remote elapsed time to the local wake request. A malformed marker
// cannot fall back to receipt time: that would make a cached sample live.
fn sampled_at(timing: &str) -> Option<time::OffsetDateTime> {
    let (ticket, age) = timing.split_once(' ')?;
    let age = age.parse::<i64>().ok().filter(|ms| *ms >= 0)?;
    time::OffsetDateTime::from_unix_timestamp_nanos(ticket.parse().ok()?)
        .ok()?
        .checked_sub(time::Duration::milliseconds(age))
}

struct Frame {
    host: Snapshot,
    section: Section,
    inventory: Option<gpu::Inventory>,
    processes: process::Rows,
    system: system::System,
}

enum Section {
    Gpu,
    Process,
    Conditions,
    System,
    Ignore,
}

impl<'a> Decoder<'a> {
    pub(super) fn new(alias: &'a str, user: &'a str) -> Self {
        Self {
            alias,
            user,
            current: None,
            slots: None,
            previous: system::Counters::default(),
            timing: Timing::Live,
            trends: Vec::new(),
        }
    }

    pub(super) fn read_template(&mut self, line: &str) -> Option<(Snapshot, Vec<bool>)> {
        self.slots.get_or_insert_default();
        let template = self.read(line)?.latest;
        Some((template, self.slots.take()?))
    }

    pub(super) fn read(&mut self, line: &str) -> Option<super::Reading> {
        match line {
            "@fleetop:deferred" | "@fleetop:trend" => self.timing = Timing::Invalid,
            marker if let Some(value) = marker.strip_prefix("@fleetop:deferred ") => {
                self.timing = sampled_at(value).map_or(Timing::Invalid, Timing::Deferred);
            }
            marker if let Some(value) = marker.strip_prefix("@fleetop:trend ") => {
                self.timing = sampled_at(value).map_or(Timing::Invalid, Timing::Trend);
            }
            "@fleetop:gpu" => {
                if let Some(slots) = &mut self.slots {
                    slots.clear();
                }
                self.current = Some(Frame {
                    host: Snapshot {
                        after_incomplete_frame: self.current.is_some(),
                        alias: self.alias.into(),
                        ssh_user: self.user.into(),
                        ..Default::default()
                    },
                    section: Section::Gpu,
                    // Frames without a source marker predate multi-vendor collection.
                    inventory: Some(gpu::Inventory::new(Vendor::Nvidia)),
                    processes: process::Rows::default(),
                    system: system::System::default(),
                });
            }
            "@fleetop:end" => {
                let mut frame = self.current.take()?;
                let timing = std::mem::take(&mut self.timing);
                frame.host.last_seen = Some(match timing {
                    Timing::Invalid => return None,
                    Timing::Live => time::OffsetDateTime::now_utc(),
                    Timing::Deferred(at) | Timing::Trend(at) => at,
                });
                frame.processes.apply(&mut frame.host);
                frame.system.finish(&mut frame.host, &mut self.previous);
                if matches!(timing, Timing::Trend(_)) {
                    self.trends.push(frame.host);
                    return None;
                }
                return Some(super::Reading {
                    latest: frame.host,
                    deferred: matches!(timing, Timing::Deferred(_)),
                    trends: std::mem::take(&mut self.trends),
                });
            }
            _ => self.current.as_mut()?.read(line, self.slots.as_mut()),
        }
        None
    }
}

impl Frame {
    fn read(&mut self, line: &str, slots: Option<&mut Vec<bool>>) {
        match line {
            marker if let Some(source) = marker.strip_prefix("@fleetop:source ") => {
                self.inventory = match source {
                    "nvidia" => Some(Vendor::Nvidia),
                    "amd" => Some(Vendor::Amd),
                    "ascend" => Some(Vendor::Ascend),
                    "tpu" => Some(Vendor::Tpu),
                    _ => None,
                }
                .map(gpu::Inventory::new);
                self.section = Section::Gpu;
            }
            marker if let Some(status) = marker.strip_prefix("@fleetop:gpu-status ") => {
                if let Some(inventory) = &mut self.inventory {
                    inventory.finish(&mut self.host, status, slots.map(Vec::as_mut_slice));
                }
                self.section = Section::Ignore;
            }
            "@fleetop:process" => self.section = Section::Process,
            "@fleetop:conditions" => self.section = Section::Conditions,
            "@fleetop:system" => self.section = Section::System,
            marker if marker.starts_with("@fleetop:") => self.section = Section::Ignore,
            _ => match self.section {
                Section::Process => {
                    let vendor = self.inventory.as_ref().map(|i| i.vendor);
                    self.processes.read(&mut self.host, vendor, line);
                }
                Section::System => self.system.read(&mut self.host, line),
                Section::Gpu => {
                    // stream.sh reserves a point field before we know whether
                    // the device, its identity or even the source is valid.
                    let slot = slots
                        .filter(|_| (5..=7).contains(&line.split(',').count()))
                        .map(|slots| {
                            slots.push(false);
                            slots.len() - 1
                        });
                    if let Some(inventory) = &mut self.inventory {
                        inventory.read(line, slot);
                    }
                }
                Section::Conditions if let Some(inventory) = &self.inventory => {
                    gpu::conditions(&mut self.host, inventory.vendor, line);
                }
                _ => {}
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitor::{sample_frame, stream};
    use futures_lite::future::block_on;

    #[test]
    fn invalid_timing_cannot_turn_cached_readings_into_live_samples() {
        for marker in [
            "@fleetop:deferred 100000000000 bad",
            "@fleetop:deferred bad 10",
            "@fleetop:deferred 100000000000 -1",
            "@fleetop:deferred",
            "@fleetop:trend 100000000000 bad",
        ] {
            let mut decoder = Decoder::new("lab", "lee");
            decoder.read(marker);
            decoder.read("@fleetop:gpu");
            assert!(decoder.read("@fleetop:end").is_none(), "{marker}");
            decoder.read("@fleetop:gpu");
            let live = decoder.read("@fleetop:end").unwrap();
            assert!(!live.deferred && live.trends.is_empty(), "{marker}");
        }
    }

    #[test]
    fn compact_cpu_counters_keep_per_core_and_task_rates() {
        let mut decoder = Decoder::new("lab", "lee");
        let mut sample = |cpu: &str, task: &str, clock: &str| {
            for line in [
                "@fleetop:gpu",
                "@fleetop:system",
                cpu,
                &cpu.replacen("cpu", "cpu2", 1),
                task,
                clock,
            ] {
                decoder.read(line);
            }
            decoder.read("@fleetop:end").unwrap().latest
        };
        sample("cpu 200 100", "t 42 lee 120 10 old name", "clock 100 20");
        let host = sample("cpu 300 140", "t 42 sam 120 60 new name", "clock 100 21");
        assert_eq!(host.cpu_percent, Some(60));
        assert_eq!(host.cpu.logical[0].percent, Some(60));
        let tasks = host.cpu.processes.unwrap();
        assert_eq!(tasks[0].percent, Some(50.));
        assert_eq!(tasks[0].program, "new name");
    }

    #[test]
    fn unknown_sources_cannot_supply_evidence_for_other_devices() {
        let host = sample_frame(
            b"@fleetop:gpu
0,T4,0,0,100
1,T4,0,0,100
@fleetop:gpu-status 0
@fleetop:process
job 1 42 10
@fleetop:source unknown
0,other,0,0,100
@fleetop:gpu-status 1
@fleetop:process
gpu 0
job 1 99 20
@fleetop:conditions
0,95,300
query-failed
@fleetop:process
ps 42 lee 1 5
args 42 123 747261696e
@fleetop:source amd
0,MI300,0,0,100
@fleetop:gpu-status 0
@fleetop:process
gpu 0
@fleetop:system
cores 8
@fleetop:end\n",
        );
        assert!(!host.gpus[0].processes_complete);
        assert_eq!(host.gpus[0].temperature_c, None);
        assert!(host.vendor_errors.is_empty());
        assert_eq!(host.free_gpus(), 1);
        assert!(host.gpus[2].idle());
        assert_eq!(host.cores, Some(8));
        let jobs = host.processes.unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].user.as_deref(), Some("lee"));
        assert_eq!(jobs[0].command_text(), Some("train"));
    }

    #[test]
    fn failed_hardware_query_does_not_discard_valid_process_coverage() {
        let host = sample_frame(
            b"@fleetop:gpu
0,T4,0,0,100
@fleetop:gpu-status 0
@fleetop:process
gpu 0
@fleetop:conditions
query-failed
@fleetop:end\n",
        );
        assert_eq!(host.free_gpus(), 1);
        assert_eq!(host.vendor_errors, [Vendor::Nvidia]);
    }

    #[test]
    fn fractional_activity_prevents_free_even_with_a_complete_empty_report() {
        let host = sample_frame(
            b"@fleetop:gpu
@fleetop:source ascend
0:0,910B,0.5,0,100
0:1,910B,0.0,0,100
0:2,910B,100.1,0,100
@fleetop:gpu-status 0
@fleetop:process
gpu 0:0
gpu 0:1
@fleetop:end\n",
        );
        assert_eq!(host.gpus_in_use(), 1);
        assert_eq!(host.free_gpus(), 1);
        assert_eq!(host.gpus[0].utilization, Some(1));
        assert_eq!(host.gpus[1].utilization, Some(0));
        assert_eq!(host.gpus[2].utilization, None);
    }

    #[test]
    fn malformed_processes_cannot_confirm_free_capacity() {
        let host = sample_frame(
            b"@fleetop:gpu
0, T4, 0, 0, 16000
@fleetop:gpu-status 0
@fleetop:process
gpu 0
@fleetop:source ascend
0:0, 910B, -, -, -
0:1, 910B, 0, -, -
@fleetop:gpu-status 0
@fleetop:process
job 0:0 42 -
job 0:1 invalid -
gpu 0:1
ps 42 lee 1 5
@fleetop:end\n",
        );
        assert_eq!(host.free_gpus(), 1);
        assert!(host.gpus[0].idle());
        assert!(host.gpus[1].used_by("lee"));
        assert!(!host.gpus[2].idle());
        assert_eq!(host.vendor_errors, [Vendor::Ascend]);
    }

    #[test]
    fn nvidia_uuid_links_mig_jobs_even_when_enumeration_changes() {
        let host = sample_frame(
            b"@fleetop:gpu
0, A100, -, 80, 40000, Enabled, GPU-a
1, T4, 0, 0, 16000, GPU-b
@fleetop:gpu-status 0
@fleetop:process
job GPU-a 42 30
job GPU-a 42 50
gpu GPU-a
gpu GPU-b
ps 42 lee 1 30
@fleetop:end\n",
        );
        assert_eq!(host.gpus[1].id.physical, "GPU-b");
        assert!(host.gpus[1].idle());
        assert!(host.gpus[0].used_by("lee"));
        let jobs = host.processes.unwrap();
        assert_eq!(jobs[0].devices.len(), 1);
        assert_eq!(jobs[0].memory_mib(), Some(80));
    }

    #[test]
    fn a_failed_source_breaks_only_its_own_chart_and_recovers_after_renumbering() {
        let mut host = Snapshot::default();
        for (sample, status) in [
            ("0, A, 80, 40, 100, -, x\n1, B, 55, 20, 100, -, y", 0),
            ("0, A, 0, 0, 100, -, x", 137),
            ("0, A, 0, 0, 100, -, x\nmalformed", 0),
            ("0, B, 60, 20, 100, -, y\n1, A, 40, 20, 100, -, x", 0),
        ] {
            host.observe(sample_frame(
                format!(
                    "@fleetop:gpu
0, T4, 25, 40, 100
@fleetop:gpu-status 0
@fleetop:source amd
{sample}
@fleetop:gpu-status {status}
@fleetop:process
gpu 0
@fleetop:system
cores 8
@fleetop:end\n"
                )
                .as_bytes(),
            ));
            assert!(host.live());
            assert_eq!(host.cores, Some(8));
            assert_eq!(host.free_gpus(), usize::from(sample.contains("malformed")));
            if status != 0 || sample.contains("malformed") {
                assert_eq!(host.gpus.len(), if status == 0 { 2 } else { 1 });
                assert_eq!(host.gpus[0].model, "T4");
                assert_eq!(host.vendor_errors, [Vendor::Amd]);
            }
        }
        assert!(host.vendor_errors.is_empty());
        assert_eq!(host.gpus[0].utilization_history.len(), 4);
        assert_eq!(host.gpus[1].utilization_history[0].value, Some(55.));
        assert_eq!(
            host.gpus[2]
                .utilization_history
                .iter()
                .map(|s| s.value)
                .collect::<Vec<_>>(),
            [Some(80.), None, Some(0.), Some(40.)]
        );
    }

    #[test]
    fn mixed_devices_keep_jobs_and_memory_on_their_physical_chip() {
        let host = sample_frame(
            b"@fleetop:gpu
0, T4, 0, 40, 16000
@fleetop:gpu-status 0
@fleetop:process
job 0 42 40
gpu 0
@fleetop:source amd
0, MI250X, 80, 300, 64000, -, die-a
1, MI250X, -, -, -, -, die-b
@fleetop:gpu-status 0
@fleetop:process
job 0 42 -
job 0 57 300
job 0 57 300
gpu 0
gpu 1
ps 42 lee 1 30
ps 57 sam 2 20
@fleetop:conditions
0, 52, 198.5
@fleetop:system
cores 8
@fleetop:end\n",
        );
        assert_eq!(host.gpus.len(), 3);
        assert_eq!(host.cores, Some(8));
        assert_eq!(host.gpus_used_by_login(), 2);
        assert_eq!(host.gpus[0].temperature_c, None);
        assert_eq!(host.gpus[1].temperature_c, Some(52));
        assert!(!host.gpus[0].used_by("sam"));
        assert!(host.gpus[1].used_by("sam"));
        assert_eq!(host.gpus[2].memory.used_mib, None);
        assert_eq!(host.gpus[2].utilization, None);
        let jobs = host.processes.unwrap();
        assert_eq!(jobs[0].devices.len(), 2);
        assert_eq!(jobs[0].memory_mib(), None);
        assert_eq!(jobs[1].memory_mib(), Some(300));
    }

    #[test]
    fn shared_gpus_join_linux_metadata_once_per_gpu_pid() {
        let output = b"@fleetop:gpu
0, NVIDIA T4, 0, 500, 16384, Disabled
1, NVIDIA T4, 0, 200, 16384, Disabled
@fleetop:gpu-status 0
@fleetop:process
job 0 42 300
job 0 57 200
gpu 0
job 1 42 200
gpu 1
ps 42 lee 129.4 900
ps 57 sam 0.1 300
ps 99 lee 1.0 10
args 42 987 707974686f6e00747261696e2e707900
@fleetop:conditions
1, 62, 43.21, 70.00, 25, 1500, 5000
@fleetop:end
";
        let host = sample_frame(output);
        assert_eq!(host.gpus_used_by_login(), 2);
        assert!(host.gpus[0].used_by("sam"));
        assert_eq!(host.gpus[1].temperature_c, Some(62));
        let jobs = host.processes.unwrap();
        assert_eq!(jobs.len(), 2);
        let job = jobs.iter().find(|p| p.pid == 42).unwrap();
        assert_eq!(job.user.as_deref(), Some("lee"));
        assert_eq!(job.command_text(), Some("python train.py"));
        assert_eq!(job.start_ticks, Some(987));
        assert_eq!(job.cpu_percent, Some(129.4));
        assert_eq!(job.runtime_secs, Some(900));
        assert_eq!(job.memory_mib(), Some(500));
        assert_eq!(job.devices[0].mib, Some(300));
        assert_eq!(job.devices[1].index, "1");
    }

    #[test]
    fn incomplete_visibility_preserves_readings_and_never_invents_idle() {
        let output = b"@fleetop:gpu
0, NVIDIA T4, 0, 500, 16384, Disabled
1, NVIDIA T4, 0, 200, 16384, Disabled
2, NVIDIA T4, N/A, 100, 16384, Disabled
3, NVIDIA T4, N/A, 0, 16384, Disabled
4, NVIDIA T4, N/A, 0, 16384, Disabled
5, NVIDIA T4, 1, 0, 16384, Disabled
@fleetop:gpu-status 0
@fleetop:process
job 0 42 300
job 0 57 100
gpu 0
job 1 42 -
gpu 1
job 2 57 -
gpu 2
gpu 3
gpu 5
ps 42 lee 0.0 230
args 42 19 610a40666c6565746f703a656e640aff00
@fleetop:end
@fleetop:gpu
0, NVIDIA T4, 0, 500, 16384, Disabled
@fleetop:gpu-status 0
@fleetop:process
@fleetop:end
";
        let (tx, rx) = async_channel::bounded(2);
        block_on(stream("eval", "lee", &output[..], tx)).unwrap();
        let host = rx.try_recv().unwrap();
        assert_eq!(host.gpus_used_by_login(), 2);
        assert_eq!(host.gpus[0].memory.used_mib, Some(500));
        assert_eq!(
            host.gpus[0].memory_by_user().collect::<Vec<_>>(),
            [(Some("lee"), 300), (None, 200)]
        );
        assert_eq!(
            host.gpus[1].memory_by_user().collect::<Vec<_>>(),
            [(None, 200)]
        );
        assert_eq!(host.gpus_in_use(), 4);
        assert_eq!(host.free_gpus(), 1);
        assert_eq!(host.gpus[3].utilization, None);
        use crate::model::Occupancy::{Free, Taken, Unknown};
        assert_eq!(host.gpus[2].occupancy(), Taken);
        assert_eq!(host.gpus[3].occupancy(), Free);
        assert_eq!(host.gpus[4].occupancy(), Unknown);
        let jobs = host.processes.unwrap();
        assert_eq!(jobs[0].memory_mib(), None);
        assert_eq!(jobs[0].command_text(), Some("a @fleetop:end �"));
        assert_eq!(jobs[1].user, None);
        let next = rx.try_recv().unwrap();
        assert!(next.processes.is_none());
        assert_eq!(next.gpus_in_use(), 0);
        assert!(!next.gpus[0].idle());
        assert_eq!(
            next.gpus[0].memory_by_user().collect::<Vec<_>>(),
            [(None, 500)]
        );
    }

    #[test]
    fn logical_cpus_follow_ids_and_retain_peaks_without_rounding_away_busy_cores() {
        let output = b"@fleetop:gpu
@fleetop:system
cpu 0 0 0 0 0 0 0 0
cpu0 0 0 0 0 0 0 0 0
cpu2 0 0 0 0 0 0 0 0
@fleetop:end
@fleetop:gpu
@fleetop:system
cpu 100 0 0 300 0 0 0 0
cpu0 10 0 0 90 0 0 0 0
cpu1 0 0 0 100 0 0 0 0
cpu2 90 0 0 10 0 0 0 0
cpu3 0 0 0 100 0 0 0 0
@fleetop:end\n";
        let (tx, rx) = async_channel::bounded(2);
        block_on(stream("lab", "lee", &output[..], tx)).unwrap();
        assert_eq!(rx.try_recv().unwrap().cpu.logical[0].percent, None);
        let cpu = rx.try_recv().unwrap().cpu;
        assert_eq!(cpu.used_cores, Some(1.0));
        assert_eq!(
            cpu.logical.iter().map(|c| c.percent).collect::<Vec<_>>(),
            [Some(10), None, Some(90), None]
        );
        assert_eq!(cpu.peaks(2).last().unwrap().percent, Some(90));
    }

    #[test]
    fn already_ignored_accelerator_jobs_leave_cpu_totals_and_process_rows_intact() {
        let output = b"@fleetop:gpu
@fleetop:system
clock 100 10
task 2 lee 10 100 0 trainer
@fleetop:end
@fleetop:gpu
0,T4,0,0,1024
@fleetop:gpu-status 0
@fleetop:process
gpu 0
job 0 2 10
ps 2 lee 1 10
args 2 10 747261696e657200
@fleetop:system
clock 100 11
task 2 lee 10 200 0 trainer
@fleetop:end\n";
        let (tx, rx) = async_channel::bounded(2);
        block_on(stream("lab", "lee", &output[..], tx)).unwrap();
        rx.try_recv().unwrap();
        let mut host = rx.try_recv().unwrap();
        let rule =
            crate::model::IgnoreRule::from_process(&host.processes.as_ref().unwrap()[0]).unwrap();
        host.apply_rules(&[rule]);
        assert!(host.cpu.top.is_empty());
        assert_eq!(host.cpu.processes.as_ref().unwrap()[0].percent, Some(100.));
        host.apply_rules(&[]);
        assert_eq!(host.cpu.top, [("lee".into(), 1.)]);
    }

    #[test]
    fn visible_cpu_processes_rank_by_interval_and_sum_by_login_without_accelerator_jobs() {
        let output = b"@fleetop:gpu
@fleetop:system
clock 100 100.00
task 2 lee 10 40000 100 trainer
task 3 sam 10 100 0 worker
task 4 lee 10 100 0 helper
task 5 bob 10 0 0 old
@fleetop:end
@fleetop:gpu
@fleetop:system
clock 100 102.00
task 2 lee 10 40000 300 trainer
task 3 sam 10 350 0 worker
task 4 lee 10 200 0 helper
task 5 bob 99 500 0 replacement
task 6 kim 5 1000 0 unseen
@fleetop:end\n";
        let (tx, rx) = async_channel::bounded(2);
        block_on(stream("lab", "lee", &output[..], tx)).unwrap();
        assert!(rx.try_recv().unwrap().cpu.top.is_empty());
        let host = rx.try_recv().unwrap();
        assert!(host.processes.is_none());
        assert_eq!(host.cpu.top, [("lee".into(), 1.5), ("sam".into(), 1.25)]);
        let tasks = host.cpu.processes.unwrap();
        assert_eq!(
            tasks.iter().map(|p| (p.pid, p.percent)).collect::<Vec<_>>(),
            [
                (3, Some(125.)),
                (2, Some(100.)),
                (4, Some(50.)),
                (5, None),
                (6, None)
            ]
        );
    }

    #[test]
    fn linux_metrics_use_interval_cpu_and_observed_sessions_even_without_gpus() {
        let output = b"@fleetop:gpu
@fleetop:system
cpu 10 0 10 80 5 0 0 0 2 0
@fleetop:end
@fleetop:gpu
@fleetop:system
cpu 30 0 15 150 10 0 0 0 12 0
cores 8
load 1.45 2.1 3.0
uptime 5623.45 6622.3
MemTotal: 8192 kB
MemAvailable: 3072 kB
users lee sam sam
@fleetop:end
";
        let (tx, rx) = async_channel::bounded(2);
        block_on(stream("eval", "alex", &output[..], tx)).unwrap();
        let first = rx.try_recv().unwrap();
        assert_eq!(first.cpu_percent, None);
        assert_eq!(first.logged_in, None);
        let host = rx.try_recv().unwrap();
        assert_eq!(host.cpu_percent, Some(25));
        assert_eq!(host.cores, Some(8));
        assert_eq!(host.load, Some(1.45));
        assert_eq!(host.uptime_secs, Some(5623));
        assert_eq!(host.ram.total_mib, Some(8));
        assert_eq!(host.ram.used_mib, Some(5));
        assert_eq!(host.logged_in.unwrap(), ["lee", "sam", "sam"]);
    }

    #[test]
    fn conditions_follow_physical_indices_and_preserve_missing_values() {
        let output = b"@fleetop:gpu
2, A100, 25, 1000, 40000, Enabled
0, T4, 30, 2048, 16000
@fleetop:gpu-status 0
@fleetop:conditions
0, 62, 43.21, 70.00, 25, 1500, 5000
2, 45, N/A, 400.00, [Not Supported], 1410, [N/A]
@fleetop:end
";
        let (tx, rx) = async_channel::bounded(1);
        block_on(stream("eval", "alex", &output[..], tx)).unwrap();
        let host = rx.try_recv().unwrap();
        assert_eq!(host.gpus_in_use(), 2);
        let [a, b] = &host.gpus[..] else { panic!() };
        assert_eq!(a.temperature_c, Some(45));
        assert_eq!(a.power_w, None);
        assert_eq!(a.power_limit_w, Some(400.));
        assert_eq!(a.fan_percent, None);
        assert_eq!(a.sm_clock_mhz, Some(1410));
        assert_eq!(a.memory_clock_mhz, None);
        assert_eq!(b.memory_clock_mhz, Some(5000));
        assert_eq!(b.fan_percent, Some(25));
        assert_eq!(b.power_w, Some(43.21));
    }

    #[test]
    fn collection_failures_are_live_observations_not_empty_devices() {
        let output = b"@fleetop:gpu\nsh: nvidia-smi: not found\n@fleetop:gpu-status 127\n@fleetop:end\n@fleetop:gpu\nFailed to initialize NVML\n@fleetop:gpu-status 9\n@fleetop:end\n@fleetop:gpu\nNo devices were found\n@fleetop:gpu-status 6\n@fleetop:end\n@fleetop:gpu\n@fleetop:gpu-status 0\n@fleetop:end\n";
        let (tx, rx) = async_channel::bounded(4);
        block_on(stream("lab", "lee", &output[..], tx)).unwrap();
        for expected in [vec![], vec![Vendor::Nvidia], vec![], vec![]] {
            let host = rx.try_recv().unwrap();
            assert!(host.live());
            assert_eq!(host.vendor_errors, expected);
        }
    }

    #[test]
    fn ambiguous_devices_are_not_free_even_with_a_process_marker() {
        let host = sample_frame(
            b"@fleetop:gpu
0,T4,0,0,16384,Disabled,GPU-a
0,T4,0,0,16384,Disabled,GPU-b
1,T4,0,0,16384,Disabled,GPU-c
@fleetop:gpu-status 0
@fleetop:process
gpu 0
gpu 1
@fleetop:end\n",
        );
        assert_eq!(host.free_gpus(), 1);
        assert_eq!(host.gpus[0].index, "1");
        assert!(host.inventory_failed());
    }

    #[test]
    fn only_device_rows_in_the_gpu_section_count_as_physical_gpus() {
        let output = b"@fleetop:gpu\n0, NVIDIA T4, 12, 500, 16384\n@fleetop:gpu-status 0\n@fleetop:process\n125, lee, 1, 2, 3\n@fleetop:end\n";
        let (tx, rx) = async_channel::bounded(1);
        block_on(stream("eval", "alex", &output[..], tx)).unwrap();
        let host = rx.try_recv().unwrap();
        assert_eq!(host.gpus.len(), 1);
        assert_eq!(host.gpus[0].model, "NVIDIA T4");
    }

    #[test]
    fn successive_frames_replace_physical_readings_and_discard_a_partial_frame() {
        let output = b"login banner
@fleetop:gpu
2, NVIDIA A100, [N/A], 4100, 40960, Enabled
3, NVIDIA L4, 70, 2048, 23034, [N/A]
@fleetop:gpu-status 0
@fleetop:end
@fleetop:gpu
2, NVIDIA A100, 8, [Not Supported], 40960, Disabled
@fleetop:gpu-status 0
@fleetop:end
@fleetop:gpu
2, NVIDIA A100, 99, 45, 40960, Disabled
";
        let (tx, rx) = async_channel::bounded(3);
        block_on(stream("train", "lee", &output[..], tx)).unwrap();
        let first = rx.try_recv().unwrap();
        assert_eq!(first.alias, "train");
        assert_eq!(first.ssh_user, "lee");
        assert_eq!(first.gpus.len(), 2);
        let gpu = &first.gpus[0];
        assert_eq!(gpu.index, "2");
        assert_eq!(gpu.model, "NVIDIA A100");
        assert!(gpu.mig_enabled);
        assert_eq!(gpu.utilization, None);
        assert_eq!(gpu.memory.used_mib, Some(4100));
        assert_eq!(gpu.memory.total_mib, Some(40960));
        let next = rx.try_recv().unwrap();
        assert_eq!(next.gpus.len(), 1);
        assert_eq!(next.gpus[0].utilization, Some(8));
        assert!(!next.gpus[0].mig_enabled);
        assert_eq!(next.gpus[0].memory.used_mib, None);
        assert!(rx.try_recv().is_err());
    }
}
