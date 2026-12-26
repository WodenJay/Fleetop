use super::{DeviceId, Snapshot};

use time::{Duration, OffsetDateTime};

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Sample {
    pub at: OffsetDateTime,
    pub value: Option<f32>,
}

impl Sample {
    pub const WINDOW: Duration = Duration::seconds(60);
}

// Retain trends through a missing device or driver error, without counting stale GPUs.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct AbsentChart {
    pub(crate) id: DeviceId,
    pub(crate) utilization: Vec<Sample>,
    pub(crate) memory: Vec<Sample>,
}

impl Snapshot {
    pub fn observe(&mut self, next: Snapshot) {
        self.observe_reading(next, false);
    }

    pub(crate) fn observe_reading(&mut self, mut next: Snapshot, deferred: bool) {
        let at = next.last_seen.unwrap_or_else(OffsetDateTime::now_utc);
        let append = |series: &mut Vec<Sample>, value| {
            // Wake latency can backdate a cached reading past the previous point.
            // Keep collection order on the chart without changing freshness.
            let at = if deferred && let Some(last) = series.last() {
                at.max(last.at)
            } else {
                at
            };
            series.retain(|s| s.at <= at && at - s.at < Sample::WINDOW);
            // Slow collection changes point spacing. Only a failed connection breaks all lines.
            if self.failure.is_some() && series.last().is_some_and(|s| s.value.is_some()) {
                series.push(Sample { at, value: None });
            }
            series.push(Sample { at, value });
        };
        next.cpu_history = std::mem::take(&mut self.cpu_history);
        append(&mut next.cpu_history, next.cpu_percent.map(f32::from));

        let mut charts = std::mem::take(&mut self.absent_charts);
        charts.extend(self.gpus.drain(..).map(|gpu| AbsentChart {
            id: gpu.id,
            utilization: gpu.utilization_history,
            memory: gpu.memory_history,
        }));
        for gpu in &mut next.gpus {
            if let Some(i) = charts.iter().position(|c| c.id == gpu.id) {
                let chart = charts.swap_remove(i);
                gpu.utilization_history = chart.utilization;
                gpu.memory_history = chart.memory;
            }
            let memory = gpu
                .memory
                .used_mib
                .zip(gpu.memory.total_mib)
                .filter(|&(_, total)| total > 0)
                .map(|(used, total)| 100. * used as f32 / total as f32);
            append(&mut gpu.utilization_history, gpu.utilization.map(f32::from));
            append(&mut gpu.memory_history, memory);
        }
        charts.retain_mut(|chart| {
            append(&mut chart.utilization, None);
            append(&mut chart.memory, None);
            chart
                .utilization
                .iter()
                .chain(&chart.memory)
                .any(|s| s.value.is_some())
        });
        next.absent_charts = charts;
        *self = next;
    }
}
