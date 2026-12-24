mod history;
pub use history::Sample;

use std::time::{Duration, Instant};
use time::OffsetDateTime;

const MAX_RETRIES: u8 = 2;

pub struct Failure {
    pub error: String,
    pub retry_at: Option<Instant>,
    retries_left: u8,
}

impl Failure {
    pub fn can_retry_now(&self) -> bool {
        self.retry_at.is_none_or(|at| at > Instant::now())
    }

    pub fn retry_now(&mut self) {
        self.retry_at = Some(Instant::now());
        self.retries_left = MAX_RETRIES;
    }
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
    failure.retry_now();
    assert!(!failure.can_retry_now());
    assert!(host.fail("offline".into()).is_some());
    assert!(host.fail("offline".into()).is_some());
    assert!(host.fail("offline".into()).is_none());
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Vendor {
    #[default]
    Nvidia,
    Amd,
    Ascend,
    Tpu,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct DeviceId {
    pub vendor: Vendor,
    pub physical: String,
}

impl Vendor {
    pub fn label(self) -> &'static str {
        match self {
            Self::Nvidia => "NVIDIA",
            Self::Amd => "AMD",
            Self::Ascend => "Ascend",
            Self::Tpu => "TPU",
        }
    }
}

#[derive(Default)]
pub struct Snapshot {
    pub last_seen: Option<OffsetDateTime>,
    pub failure: Option<Failure>,
    pub vendor_errors: Vec<Vendor>,
    pub alias: String,
    pub ssh_user: String,
    pub cpu_percent: Option<u8>,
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
}

#[derive(Default)]
pub struct Process {
    pub pid: u32,
    pub start_ticks: Option<u64>,
    pub user: Option<String>,
    pub cpu_percent: Option<f32>,
    pub runtime_secs: Option<u64>,
    pub command: Option<String>,
    pub devices: Vec<DeviceUsage>,
}

pub struct DeviceUsage {
    pub id: DeviceId,
    pub index: String,
    pub mib: Option<u64>,
}

impl Process {
    pub fn memory_mib(&self) -> Option<u64> {
        self.devices
            .iter()
            .try_fold(0u64, |sum, d| sum.checked_add(d.mib?))
    }
}

#[derive(Clone, Default)]
pub struct Memory {
    pub used_mib: Option<u64>,
    pub total_mib: Option<u64>,
}

#[derive(Clone, Default)]
pub struct Gpu {
    pub id: DeviceId,
    /// Current local identifier, e.g. card:chip. Not a history key.
    pub index: String,
    pub model: String,
    pub mig_enabled: bool,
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
    /// Known owners. Only Some(empty) confirms no processes.
    pub allocations: Option<Vec<Allocation>>,
}

#[derive(Clone)]
pub struct Allocation {
    pub user: String,
    /// Sum of reported job memory, absent if no job reports a value.
    pub mib: Option<u64>,
}

impl Snapshot {
    pub fn fail(&mut self, error: String) -> Option<Instant> {
        let remaining = self
            .failure
            .as_ref()
            .map_or(MAX_RETRIES, |f| f.retries_left);
        let retry_at = (remaining > 0).then(|| Instant::now() + Duration::from_secs(30));
        self.failure = Some(Failure {
            error,
            retry_at,
            retries_left: remaining.saturating_sub(1),
        });
        retry_at
    }

    pub fn live(&self) -> bool {
        self.last_seen.is_some() && self.failure.is_none()
    }

    pub fn free_gpus(&self) -> usize {
        self.gpus.iter().filter(|gpu| gpu.idle()).count()
    }

    pub fn gpus_in_use(&self) -> usize {
        self.gpus.iter().filter(|gpu| self.gpu_in_use(gpu)).count()
    }

    pub fn gpu_in_use(&self, gpu: &Gpu) -> bool {
        gpu.utilization.is_some_and(|u| u > 0)
            || gpu
                .allocations
                .as_ref()
                .is_some_and(|owners| !owners.is_empty())
            || self
                .processes
                .iter()
                .flatten()
                .any(|job| job.devices.iter().any(|d| d.id == gpu.id))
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
    fn unattributed_mib(&self) -> Option<u64> {
        let known = self
            .allocations
            .iter()
            .flatten()
            .filter_map(|a| a.mib)
            .try_fold(0u64, u64::checked_add)?;
        self.memory.used_mib?.checked_sub(known)
    }

    pub fn memory_by_user(&self) -> impl Iterator<Item = (Option<&str>, u64)> {
        let owners = self.allocations.as_deref().unwrap_or_default();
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

    // Interpolate segments rather than totals so rounding cannot create Unknown usage.
    // Changes in ownership or visibility take effect immediately.
    pub fn interpolate_memory(&mut self, from: &Gpu, to: &Gpu, mix: impl Fn(u64, u64) -> u64) {
        if let (Some(before), Some(after), Some(owners)) =
            (&from.allocations, &to.allocations, &mut self.allocations)
            && before
                .iter()
                .map(|a| (&a.user, a.mib.is_some()))
                .eq(after.iter().map(|a| (&a.user, a.mib.is_some())))
            && let Some((a, b)) = from.unattributed_mib().zip(to.unattributed_mib())
            && (a == 0) == (b == 0)
        {
            for ((a, b), owner) in before.iter().zip(after).zip(owners.iter_mut()) {
                owner.mib = a.mib.zip(b.mib).map(|(a, b)| mix(a, b));
            }
            self.memory.used_mib =
                Some(owners.iter().filter_map(|a| a.mib).sum::<u64>() + mix(a, b));
        }
    }

    pub fn used_by(&self, user: &str) -> bool {
        self.allocations.iter().flatten().any(|a| a.user == user)
    }

    pub fn idle(&self) -> bool {
        matches!(self.utilization, None | Some(0))
            && matches!(self.allocations.as_deref(), Some([]))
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
                allocations: Some(vec![
                    Allocation {
                        user: "sam".into(),
                        mib: Some(20),
                    },
                    Allocation {
                        user: "lee".into(),
                        mib: Some(50),
                    },
                ]),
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
        let mut host = crate::test_support::training();
        let gpu = &mut host.gpus[0];
        gpu.memory.used_mib = Some(80);
        assert_eq!(gpu.memory_by_user().collect::<Vec<_>>(), [(None, 80)]);
        gpu.memory.used_mib = None;
        assert_eq!(
            gpu.memory_by_user().collect::<Vec<_>>(),
            [(Some("lee"), 100)]
        );
    }

    #[test]
    fn zero_utilization_only_means_idle_without_allocations() {
        let mut gpu = Gpu::default();
        assert!(!gpu.idle());
        gpu.utilization = Some(0);
        assert!(!gpu.idle());
        gpu.allocations = Some(vec![]);
        assert!(gpu.idle());
        gpu.allocations = Some(vec![Allocation {
            user: "lee".into(),
            mib: Some(100),
        }]);
        assert!(!gpu.idle());
    }
}
