mod cpu;
pub use cpu::{Cpu, CpuProcess, LogicalCpu};
mod diagnostic;
mod history;
pub use diagnostic::{Cause, Diagnostic, Measurement};
pub mod ignored;
pub use history::Sample;
pub use ignored::IgnoreRule;

use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use time::OffsetDateTime;

// Allow five seconds of jitter between ten-second collection rounds.
const MAX_SAMPLE_AGE: time::Duration = time::Duration::seconds(15);

/// Consecutive availability evidence for one Server.
#[derive(Default)]
pub struct Confirmation {
    previous_free: Option<(u64, OffsetDateTime)>,
}

impl Confirmation {
    pub fn observe(&mut self, reading: Option<&Snapshot>) -> bool {
        self.observe_at(reading, OffsetDateTime::now_utc())
    }

    pub fn observe_at(&mut self, reading: Option<&Snapshot>, now: OffsetDateTime) -> bool {
        if reading.is_some_and(|host| host.after_incomplete_frame) {
            self.previous_free = None;
        }
        let free = reading
            .filter(|host| host.live_at(now) && host.gpus.iter().any(Gpu::idle))
            .and_then(|host| Some((host.destination, host.last_seen?)));
        let confirmed = self
            .previous_free
            .zip(free)
            .is_some_and(|((old, a), (new, b))| old == new && b > a && b - a <= MAX_SAMPLE_AGE);
        self.previous_free = free;
        confirmed
    }
}

const MAX_RETRIES: u8 = 2;

mod deadline;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Failure {
    pub error: String,
    #[serde(with = "deadline")]
    pub retry_at: Option<Instant>,
    retries_left: u8,
    #[serde(skip)]
    query_after: Option<Instant>,
}

impl Failure {
    pub fn retry_in_seconds(&self) -> Option<u64> {
        self.retry_at.map(|at| {
            at.saturating_duration_since(Instant::now())
                .as_secs_f64()
                .ceil() as u64
        })
    }

    pub fn can_retry_now(&self) -> bool {
        self.retry_at.is_none_or(|at| at > Instant::now())
    }

    pub(crate) fn expedite(&mut self, now: Instant) -> bool {
        if self.query_after.is_some_and(|at| now >= at) && self.retry_at.is_some_and(|at| now < at)
        {
            self.retry_at = Some(now);
            return true;
        }
        false
    }

    pub fn retry_now(&mut self) -> bool {
        if !self.can_retry_now() {
            return false;
        }
        self.retry_at = Some(Instant::now());
        self.retries_left = MAX_RETRIES;
        true
    }
}

#[test]
fn completed_sample_renews_both_thirty_second_retries() {
    let mut host = Snapshot::default();
    let start = Instant::now();
    let fail = |host: &mut Snapshot, seconds| {
        host.connection_failed_at(
            "offline".into(),
            true,
            start + Duration::from_secs(seconds),
            None,
        )
    };
    assert_eq!(fail(&mut host, 0), Some(start + Duration::from_secs(30)));
    assert_eq!(fail(&mut host, 30), Some(start + Duration::from_secs(60)));
    host.observe(Snapshot::default());
    assert_eq!(fail(&mut host, 65), Some(start + Duration::from_secs(95)));
    assert_eq!(fail(&mut host, 95), Some(start + Duration::from_secs(125)));
    assert_eq!(fail(&mut host, 125), None);
}

#[test]
fn exhausted_host_stays_stopped_until_manual_retry() {
    let mut host = Snapshot::default();
    for _ in 0..3 {
        host.fail("offline".into());
    }
    assert!(host.fail("still offline".into()).is_none());
    let failure = host.failure.as_mut().unwrap();
    assert_eq!(failure.error, "still offline");
    assert!(failure.can_retry_now());
    assert!(failure.retry_now());
    assert!(!failure.can_retry_now());
    assert!(!failure.retry_now());
    assert!(host.fail("offline".into()).is_some());
    assert!(host.fail("offline".into()).is_some());
    assert!(host.fail("offline".into()).is_none());
}

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Vendor {
    #[default]
    Nvidia,
    Amd,
    Ascend,
    Tpu,
}

#[derive(
    Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct DeviceId {
    pub vendor: Vendor,
    pub physical: String,
}

impl Vendor {
    pub fn device_label(self, index: &str) -> String {
        format!("{} {index}", self.label())
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Nvidia => "NVIDIA",
            Self::Amd => "AMD",
            Self::Ascend => "Ascend",
            Self::Tpu => "TPU",
        }
    }
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Snapshot {
    /// A partial frame was abandoned before this sample.
    #[serde(skip)]
    pub after_incomplete_frame: bool,
    /// Opaque generation, so clients can detect retargets even across skipped frames.
    pub destination: u64,
    pub last_seen: Option<OffsetDateTime>,
    pub failure: Option<Failure>,
    pub vendor_errors: Vec<Vendor>,
    pub diagnostics: Vec<Diagnostic>,
    pub alias: String,
    pub ssh_user: String,
    pub cpu_percent: Option<u8>,
    #[serde(default)]
    pub cpu: Cpu,
    pub cpu_history: Vec<Sample>,
    pub absent_charts: Vec<history::AbsentChart>,
    pub cores: Option<u32>,
    pub load: Option<f32>,
    pub uptime_secs: Option<u64>,
    pub logged_in: Option<Vec<String>>,
    pub ram: Memory,
    pub gpus: Vec<Gpu>,
    /// None means the process list is unavailable, not empty.
    pub processes: Option<Vec<Process>>,
    pub ignored_processes: Vec<Process>,
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Process {
    pub pid: u32,
    pub start_ticks: Option<u64>,
    pub user: Option<String>,
    pub cpu_percent: Option<f32>,
    pub runtime_secs: Option<u64>,
    pub command: Option<ProcessCommand>,
    pub devices: Vec<DeviceUsage>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct ProcessCommand {
    pub text: String,
    pub program: Option<String>,
    pub(crate) hash: [u8; 32],
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct DeviceUsage {
    pub id: DeviceId,
    pub index: String,
    pub mib: Option<u64>,
}

impl Process {
    pub fn command_text(&self) -> Option<&str> {
        self.command.as_ref().map(|command| command.text.as_str())
    }

    pub fn memory_mib(&self) -> Option<u64> {
        self.devices
            .iter()
            .try_fold(0u64, |sum, d| sum.checked_add(d.mib?))
    }
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Memory {
    pub used_mib: Option<u64>,
    pub total_mib: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Occupancy {
    Free,
    Taken,
    Unknown,
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Gpu {
    pub id: DeviceId,
    /// Current local identifier, e.g. card:chip. Not a history key.
    pub index: String,
    pub model: String,
    pub mig_enabled: bool,
    pub mig_known: bool,
    pub utilization: Option<u8>,
    pub memory: Memory,
    pub utilization_history: Vec<Sample>,
    pub memory_history: Vec<Sample>,
    pub temperature_c: Option<i32>,
    pub power_w: Option<f32>,
    pub power_limit_w: Option<f32>,
    pub fan_percent: Option<u8>,
    pub sm_clock_mhz: Option<u32>,
    pub memory_clock_mhz: Option<u32>,
    pub processes_complete: bool,
    /// A process can be visible even when its User is not.
    pub has_jobs: bool,
    pub allocations: Vec<Allocation>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Allocation {
    pub user: String,
    /// Sum of reported job memory, absent for missing or contradictory evidence.
    pub mib: Option<u64>,
}

impl Snapshot {
    pub fn vendor_labels(&self) -> bool {
        self.gpus.iter().any(|gpu| gpu.id.vendor != Vendor::Nvidia)
            || self.vendor_errors.iter().any(|v| *v != Vendor::Nvidia)
    }
}

impl Snapshot {
    pub fn fail(&mut self, error: String) -> Option<Instant> {
        self.connection_failed_at(error, false, Instant::now(), None)
    }

    pub(crate) fn connection_failed_at(
        &mut self,
        error: String,
        transient: bool,
        now: Instant,
        delay: Option<Duration>,
    ) -> Option<Instant> {
        let remaining = self
            .failure
            .as_ref()
            .map_or(MAX_RETRIES, |f| f.retries_left);
        let retry_at = (remaining > 0).then(|| now + delay.unwrap_or(Duration::from_secs(30)));
        self.failure = Some(Failure {
            error,
            retry_at,
            retries_left: remaining.saturating_sub(1),
            query_after: transient.then(|| now + Duration::from_secs(1)),
        });
        retry_at
    }

    pub fn live(&self) -> bool {
        self.live_at(OffsetDateTime::now_utc())
    }

    pub fn live_at(&self, now: OffsetDateTime) -> bool {
        self.failure.is_none()
            && self
                .last_seen
                .is_some_and(|at| (time::Duration::ZERO..=MAX_SAMPLE_AGE).contains(&(now - at)))
    }

    pub(crate) fn refresh_allocations(&mut self) {
        let Some(jobs) = &self.processes else { return };
        for gpu in &mut self.gpus {
            // Include anonymous and ignored jobs in the consistency check, never in attribution.
            let reported = jobs
                .iter()
                .chain(&self.ignored_processes)
                .flat_map(|job| &job.devices)
                .filter(|d| d.id == gpu.id)
                .filter_map(|d| d.mib)
                .try_fold(0u64, u64::checked_add);
            let consistent =
                reported.is_some_and(|sum| gpu.memory.used_mib.is_none_or(|used| sum <= used));
            let mut users = BTreeMap::<String, Option<u64>>::new();
            gpu.has_jobs = false;
            for job in jobs {
                for device in job.devices.iter().filter(|d| d.id == gpu.id) {
                    gpu.has_jobs = true;
                    if let Some(user) = &job.user {
                        let known = users.entry(user.clone()).or_default();
                        if consistent && let Some(mib) = device.mib {
                            *known = Some(known.unwrap_or_default() + mib);
                        }
                    }
                }
            }
            gpu.allocations = users
                .into_iter()
                .map(|(user, mib)| Allocation { user, mib })
                .collect();
        }
    }

    pub fn oldest_runtime_secs(&self, id: &DeviceId, user: &str) -> Option<u64> {
        self.processes
            .as_ref()?
            .iter()
            .filter(|job| job.user.as_deref() == Some(user))
            .filter(|job| job.devices.iter().any(|d| &d.id == id))
            .filter_map(|job| job.runtime_secs)
            .max()
    }

    pub fn device_memory(&self) -> (Memory, BTreeMap<Option<&str>, u64>) {
        let mut users = BTreeMap::<Option<&str>, u64>::new();
        if self.gpus.is_empty() {
            return (Memory::default(), users);
        }
        let sum = Memory {
            used_mib: self
                .gpus
                .iter()
                .try_fold(0u64, |sum, gpu| sum.checked_add(gpu.memory.used_mib?)),
            total_mib: self
                .gpus
                .iter()
                .try_fold(0u64, |sum, gpu| sum.checked_add(gpu.memory.total_mib?)),
        };
        for gpu in &self.gpus {
            for (name, mib) in gpu.memory_by_user() {
                let used = users.entry(name).or_default();
                *used = used.saturating_add(mib);
            }
        }
        (sum, users)
    }

    pub fn free_gpus(&self) -> usize {
        if !self.live() {
            return 0;
        }
        self.gpus.iter().filter(|gpu| gpu.idle()).count()
    }

    pub fn gpus_in_use(&self) -> usize {
        self.gpus
            .iter()
            .filter(|gpu| gpu.occupancy() == Occupancy::Taken)
            .count()
    }

    pub fn gpus_used_by_login(&self) -> usize {
        self.gpus
            .iter()
            .filter(|gpu| gpu.used_by(&self.ssh_user))
            .count()
    }
}

impl Gpu {
    /// Device and process queries run separately. If allocations exceed the
    /// measured usage, their attribution is unreliable for this frame.
    pub fn unattributed_mib(&self) -> Option<u64> {
        if self.allocations.is_empty() && (self.has_jobs || !self.processes_complete) {
            return None;
        }
        let known = self
            .allocations
            .iter()
            .filter_map(|a| a.mib)
            .try_fold(0u64, u64::checked_add)?;
        self.memory.used_mib?.checked_sub(known)
    }

    pub fn memory_by_user(&self) -> impl Iterator<Item = (Option<&str>, u64)> {
        let owners = self.allocations.as_slice();
        let (owners, unknown) = match (self.memory.used_mib, self.unattributed_mib()) {
            (Some(used), None) => (&[][..], used),
            (_, unknown) => (owners, unknown.unwrap_or_default()),
        };
        owners
            .iter()
            .filter_map(|a| Some((Some(a.user.as_str()), a.mib?)))
            .chain([(None, unknown)])
            .filter(|(_, mib)| *mib > 0)
    }

    pub fn used_by(&self, user: &str) -> bool {
        self.allocations.iter().any(|a| a.user == user)
    }

    pub fn occupancy(&self) -> Occupancy {
        if self.has_jobs || self.utilization.is_some_and(|u| u > 0) {
            Occupancy::Taken
        } else if self.processes_complete {
            Occupancy::Free
        } else {
            Occupancy::Unknown
        }
    }

    pub fn idle(&self) -> bool {
        self.occupancy() == Occupancy::Free
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_device_counts_once_for_the_host_login() {
        let mut host = Snapshot {
            ssh_user: "lee".into(),
            gpus: vec![Gpu {
                has_jobs: true,
                allocations: vec![
                    Allocation {
                        user: "sam".into(),
                        mib: Some(20),
                    },
                    Allocation {
                        user: "lee".into(),
                        mib: Some(50),
                    },
                ],
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(host.gpus_used_by_login(), 1);
        host.ssh_user = "alex".into();
        assert_eq!(host.gpus_used_by_login(), 0);
    }

    #[test]
    fn conflicting_process_totals_do_not_overstate_used_memory() {
        let mut gpu = Gpu {
            allocations: vec![Allocation {
                user: "lee".into(),
                mib: Some(100),
            }],
            ..Default::default()
        };
        gpu.memory.used_mib = Some(80);
        assert_eq!(gpu.memory_by_user().collect::<Vec<_>>(), [(None, 80)]);
        gpu.memory.used_mib = None;
        assert_eq!(
            gpu.memory_by_user().collect::<Vec<_>>(),
            [(Some("lee"), 100)]
        );
    }

    #[test]
    fn occupancy_needs_positive_evidence_for_both_taken_and_free() {
        let mut gpu = Gpu::default();
        assert_eq!(gpu.occupancy(), Occupancy::Unknown);
        gpu.utilization = Some(0);
        assert_eq!(gpu.occupancy(), Occupancy::Unknown);
        gpu.has_jobs = true;
        assert_eq!(gpu.occupancy(), Occupancy::Taken);
        gpu.processes_complete = true;
        assert_eq!(gpu.occupancy(), Occupancy::Taken);
        gpu.has_jobs = false;
        gpu.utilization = None;
        assert_eq!(gpu.occupancy(), Occupancy::Free);
        gpu.utilization = Some(1);
        assert_eq!(gpu.occupancy(), Occupancy::Taken);
    }
}
