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
    pub ram: Memory,
    pub gpus: Vec<Gpu>,
}

#[derive(Default)]
pub struct Memory {
    pub used_mib: Option<u64>,
    pub total_mib: Option<u64>,
}

#[derive(Default)]
pub struct Gpu {
    pub index: u32,
    pub model: String,
    pub mig_enabled: bool,
    pub utilization: Option<u8>,
    pub memory: Memory,
    /// Per-user totals. None means process visibility is incomplete.
    pub allocations: Option<Vec<Allocation>>,
}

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
