mod history;

use std::time::{Duration, Instant};
use time::OffsetDateTime;

pub struct Failure {
    pub error: String,
    pub retry_at: Instant,
}

impl Failure {
    pub fn new(error: String) -> Self {
        Self {
            error,
            retry_at: Instant::now() + Duration::from_secs(30),
        }
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum GpuIssue {
    MissingTool,
    Driver,
    NoDevices,
}

#[derive(Default)]
pub struct Snapshot {
    pub last_seen: Option<OffsetDateTime>,
    pub failure: Option<Failure>,
    pub gpu_issue: Option<GpuIssue>,
    pub alias: String,
    pub ssh_user: String,
    pub cpu_percent: Option<u8>,
    pub cpu_history: Vec<Option<f32>>,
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
    pub index: u32,
    pub mib: Option<u64>,
}

impl Process {
    pub fn memory_mib(&self) -> Option<u64> {
        self.devices.iter().map(|device| device.mib).sum()
    }
}

#[derive(Clone, Default)]
pub struct Memory {
    pub used_mib: Option<u64>,
    pub total_mib: Option<u64>,
}

#[derive(Clone, Default)]
pub struct Gpu {
    pub index: u32,
    pub model: String,
    pub mig_enabled: bool,
    pub utilization: Option<u8>,
    pub memory: Memory,
    /// Chronological percentages. Missing intervals remain None.
    pub utilization_history: Vec<Option<f32>>,
    pub memory_history: Vec<Option<f32>>,
    pub temperature_c: Option<i32>,
    pub power_w: Option<f32>,
    pub power_limit_w: Option<f32>,
    pub fan_percent: Option<u8>,
    pub sm_clock_mhz: Option<u32>,
    pub memory_clock_mhz: Option<u32>,
    /// Known owners. Only Some(empty) confirms no processes.
    pub allocations: Option<Vec<Allocation>>,
}

#[derive(Clone)]
pub struct Allocation {
    pub user: String,
    pub mib: u64,
}

impl Snapshot {
    pub fn live(&self) -> bool {
        self.last_seen.is_some() && self.failure.is_none()
    }

    pub fn mine(&self) -> usize {
        self.gpus
            .iter()
            .filter(|gpu| gpu.used_by(&self.ssh_user))
            .count()
    }
}

impl Gpu {
    /// Device and process queries run separately. If allocations exceed the
    /// measured usage, their attribution is unreliable for this frame.
    pub fn memory_by_user(&self) -> impl Iterator<Item = (Option<&str>, u64)> {
        let owners = self.allocations.as_deref().unwrap_or_default();
        let known = owners.iter().map(|a| a.mib).sum::<u64>();
        let used = self.memory.used_mib.unwrap_or(known);
        let (owners, unknown) = if known > used {
            (&[][..], used)
        } else {
            (owners, used - known)
        };
        owners
            .iter()
            .map(|a| (Some(a.user.as_str()), a.mib))
            .chain([(None, unknown)])
            .filter(|(_, mib)| *mib > 0)
    }

    pub fn used_by(&self, user: &str) -> bool {
        self.allocations.iter().flatten().any(|a| a.user == user)
    }

    pub fn idle(&self) -> bool {
        self.utilization == Some(0) && self.allocations.as_deref().is_some_and(<[_]>::is_empty)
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
                        mib: 20,
                    },
                    Allocation {
                        user: "lee".into(),
                        mib: 50,
                    },
                ]),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(host.mine(), 1);
        host.ssh_user = "alex".into();
        assert_eq!(host.mine(), 0);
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
            mib: 100,
        }]);
        assert!(!gpu.idle());
    }
}
