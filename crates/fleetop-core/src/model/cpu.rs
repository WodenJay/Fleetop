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
    #[serde(skip)]
    pub(crate) start_ticks: u64,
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

impl super::Snapshot {
    pub(crate) fn rank_cpu_users(&mut self) {
        let mut users = std::collections::BTreeMap::new();
        for task in self.cpu.processes.iter().flatten() {
            let Some(percent) = task.percent.filter(|v| *v > 0.) else {
                continue;
            };
            // Only an already matched accelerator job has an exact command identity.
            if self.ignored_processes.iter().any(|job| {
                job.pid == task.pid
                    && job.start_ticks == Some(task.start_ticks)
                    && job.user.as_ref() == Some(&task.user)
            }) {
                continue;
            }
            *users.entry(task.user.as_str()).or_insert(0.) += percent / 100.;
        }
        let mut ranked: Vec<_> = users.into_iter().collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
        self.cpu.top = ranked
            .into_iter()
            .take(3)
            .map(|(name, used)| (name.to_owned(), used))
            .collect();
    }

    pub fn matches_cpu(&self, display_name: &str, search: &str) -> bool {
        let text = search.to_lowercase();
        let contains = |value: &str| value.to_lowercase().contains(&text);
        contains(&self.alias)
            || contains(display_name)
            || self.cpu.model.as_deref().is_some_and(contains)
            || self.cpu.processes.iter().flatten().any(|p| {
                contains(&p.user)
                    || contains(&p.program)
                    || (text == "you" && p.user == self.ssh_user)
            })
    }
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
