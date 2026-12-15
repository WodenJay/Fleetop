use super::Snapshot;

const LIMIT: usize = 60;

// Retain trends through a missing device or driver error, without counting stale GPUs.
pub struct AbsentChart {
    index: u32,
    utilization: Vec<Option<f32>>,
    memory: Vec<Option<f32>>,
}

fn append(series: &mut Vec<Option<f32>>, gaps: usize, value: Option<f32>) {
    series.resize(series.len() + gaps, None);
    series.push(value);
    series.drain(..series.len().saturating_sub(LIMIT));
}

impl Snapshot {
    pub fn observe(&mut self, mut next: Snapshot) {
        let gaps = self.last_seen.zip(next.last_seen).map_or(0, |(last, now)| {
            let elapsed = (now - last).whole_seconds();
            (elapsed - 1).clamp(i64::from(self.failure.is_some()), LIMIT as i64 - 1) as usize
        });
        next.cpu_history = std::mem::take(&mut self.cpu_history);
        append(&mut next.cpu_history, gaps, next.cpu_percent.map(f32::from));

        let mut charts = std::mem::take(&mut self.absent_charts);
        charts.extend(self.gpus.drain(..).map(|gpu| AbsentChart {
            index: gpu.index,
            utilization: gpu.utilization_history,
            memory: gpu.memory_history,
        }));
        for gpu in &mut next.gpus {
            if let Some(i) = charts.iter().position(|c| c.index == gpu.index) {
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
            append(
                &mut gpu.utilization_history,
                gaps,
                gpu.utilization.map(f32::from),
            );
            append(&mut gpu.memory_history, gaps, memory);
        }
        charts.retain_mut(|chart| {
            append(&mut chart.utilization, gaps, None);
            append(&mut chart.memory, gaps, None);
            chart
                .utilization
                .iter()
                .chain(&chart.memory)
                .any(Option::is_some)
        });
        next.absent_charts = charts;
        *self = next;
    }
}
