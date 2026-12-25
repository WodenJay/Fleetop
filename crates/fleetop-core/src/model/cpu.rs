use serde::{Deserialize, Serialize};

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Cpu {
    pub model: Option<String>,
    pub cores: Option<u32>,
    pub used_cores: Option<f32>,
    pub logical: Vec<LogicalCpu>,
    pub top: Vec<(String, f32)>,
    pub processes: Option<Vec<CpuProcess>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trend: Vec<Option<f32>>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct CpuProcess {
    pub pid: u32,
    pub user: String,
    pub program: String,
    /// One fully busy logical CPU is 100%.
    pub percent: Option<f32>,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct LogicalCpu {
    pub id: u32,
    pub percent: Option<u8>,
}

pub struct CpuPeak {
    pub first: u32,
    pub last: u32,
    pub percent: Option<u8>,
}

impl Cpu {
    pub fn usage<'a>(cpus: impl Iterator<Item = &'a Self>) -> Option<(f32, u64)> {
        let (used, total) = cpus
            .filter_map(|cpu| cpu.used_cores.zip(cpu.cores))
            .fold((0., 0u64), |(used, n), (v, c)| (used + v, n + u64::from(c)));
        (total > 0).then_some((used, total))
    }

    /// Preserve hot spots and the actual logical IDs even with offline CPUs.
    pub fn peaks(&self, limit: usize) -> impl ExactSizeIterator<Item = CpuPeak> {
        let n = self.logical.len();
        let count = n.min(limit);
        (0..count).map(move |i| {
            let group = &self.logical[i * n / count..(i + 1) * n / count];
            CpuPeak {
                first: group[0].id,
                last: group[group.len() - 1].id,
                percent: group.iter().filter_map(|c| c.percent).max(),
            }
        })
    }
}
