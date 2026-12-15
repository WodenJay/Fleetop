use crate::model::Snapshot;

#[derive(Default)]
pub(super) struct System {
    ticks: Option<Ticks>,
    total_kib: Option<u64>,
    available_kib: Option<u64>,
}

pub(super) struct Ticks {
    total: u64,
    idle: u64,
}

impl Ticks {
    fn parse(mut fields: std::str::SplitWhitespace<'_>) -> Option<Self> {
        // guest and guest_nice are already included in user and nice.
        let mut counters = [0u64; 8];
        for value in &mut counters {
            *value = fields.next()?.parse().ok()?;
        }
        Some(Self {
            idle: counters[3].checked_add(counters[4])?,
            total: counters.into_iter().try_fold(0u64, u64::checked_add)?,
        })
    }

    fn percent(&self, previous: &Self) -> Option<u8> {
        let total = self.total.checked_sub(previous.total)?;
        let idle = self.idle.checked_sub(previous.idle)?;
        let busy = total.checked_sub(idle)?;
        (total > 0).then(|| (100. * busy as f64 / total as f64).round() as u8)
    }
}

impl System {
    pub fn read(&mut self, host: &mut Snapshot, line: &str) {
        let mut fields = line.split_whitespace();
        match fields.next() {
            Some("cpu") => self.ticks = Ticks::parse(fields),
            Some("cores") => {
                host.cores = fields
                    .next()
                    .and_then(|s| s.parse().ok())
                    .filter(|&n| n > 0)
            }
            Some("load") => {
                host.load = fields
                    .next()
                    .and_then(|s| s.parse::<f32>().ok())
                    .filter(|n| n.is_finite() && *n >= 0.)
            }
            Some("uptime") => {
                host.uptime_secs = fields
                    .next()
                    .and_then(|s| s.split('.').next()?.parse().ok())
            }
            Some("MemTotal:") => self.total_kib = fields.next().and_then(|s| s.parse().ok()),
            Some("MemAvailable:") => {
                self.available_kib = fields.next().and_then(|s| s.parse().ok())
            }
            Some("users") => host.logged_in = Some(fields.map(str::to_owned).collect()),
            _ => {}
        }
    }

    pub fn finish(&mut self, host: &mut Snapshot, previous: &mut Option<Ticks>) {
        let sample = std::mem::take(self);
        if let Some(total) = sample.total_kib.filter(|&n| n > 0) {
            host.ram.total_mib = Some(total / 1024);
            host.ram.used_mib = sample
                .available_kib
                .and_then(|n| total.checked_sub(n))
                .map(|n| n / 1024);
        }
        if let (Some(now), Some(last)) = (&sample.ticks, previous.as_ref()) {
            host.cpu_percent = now.percent(last);
        }
        *previous = sample.ticks;
    }
}
