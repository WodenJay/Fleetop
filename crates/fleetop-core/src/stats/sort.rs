use super::{Row, View};
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Column {
    Name,
    Time,
    Days,
    Peak,
    Shared,
    Exclusive,
    #[default]
    Usage,
    Upload,
    Download,
    Coverage,
    Breaks,
    Occupancy,
    Idle,
    Unknown,
    Efficiency,
}

impl Column {
    pub fn default_ascending(self) -> bool {
        self == Self::Name
    }

    pub fn compare(self, view: View, a: &Row, b: &Row) -> Ordering {
        if self == Self::Name {
            return a.name.cmp(&b.name);
        }
        let value = |r: &Row| {
            let t = &r.totals;
            Some(match self {
                Self::Usage if view == View::Monitoring => t.bytes() as f64,
                Self::Usage => t.card_seconds as f64,
                Self::Time if view == View::Monitoring => t.observed_seconds as f64,
                Self::Time => t.seconds as f64,
                Self::Days => t.active_days as f64,
                Self::Peak => t.peak as f64,
                Self::Shared => t.shared_seconds as f64,
                Self::Exclusive => t.exclusive_seconds as f64,
                Self::Upload => t.upload as f64,
                Self::Download => t.download as f64,
                Self::Breaks => t.interruptions as f64,
                Self::Coverage => t.coverage,
                Self::Occupancy => t.occupancy()?,
                Self::Idle => 1. - t.occupancy()?,
                Self::Unknown => t.unknown_seconds as f64,
                Self::Efficiency => (t.efficiency.seconds > 0).then_some(t.efficiency.mean)?,
                Self::Name => unreachable!(),
            })
        };
        value(a).partial_cmp(&value(b)).unwrap_or(Ordering::Equal)
    }
}
