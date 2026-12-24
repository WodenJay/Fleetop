use crate::{model::Snapshot, settings::Mode};

pub fn columns(devices: usize, container_width: f32) -> usize {
    match devices {
        4 | 8 if container_width <= 520. => 2,
        8 if container_width <= 930. => 4,
        // Leave room for the index and percentage even on nonstandard chip counts.
        n => n
            .max(1)
            .min((((container_width - 20.) / 84.) as usize).max(2)),
    }
}

pub(super) fn basis(count: usize, width: f32) -> f32 {
    let cols = columns(count, width);
    92. * cols as f32 + 6. * (cols - 1) as f32 + 26.
}

// Only the invariant part of a card is shared within a dashboard frame.
// Status text and wrapping grids need the width that flex assigns each host.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum HeightKey {
    Connecting,
    OverviewRows(usize),
    OverviewMessage,
    Devices(usize),
    VariableGrid { wrap_usage: bool },
    Empty { subtitle: bool, metrics: bool },
}

impl HeightKey {
    pub(super) fn separate_status(self) -> bool {
        !matches!(self, Self::Connecting | Self::OverviewRows(_))
    }

    pub(super) fn separate_grid(self) -> Option<bool> {
        match self {
            Self::VariableGrid { wrap_usage } => Some(wrap_usage),
            _ => None,
        }
    }
}

pub(super) fn height_key(host: &Snapshot, width: f32, mode: Mode, subtitle: bool) -> HeightKey {
    let count = host.gpus.len();
    if count == 0
        && (mode == Mode::Overview || !subtitle)
        && host.last_seen.is_none()
        && host.failure.is_none()
        && host.vendor_errors.is_empty()
    {
        return HeightKey::Connecting;
    }
    if mode == Mode::Overview {
        // The fixed Unreachable label can share a height. Driver messages can wrap.
        if count == 0 && host.failure.is_none() {
            return HeightKey::OverviewMessage;
        }
        return HeightKey::OverviewRows(count.div_ceil(usize::from(super::overview::GPU_COLUMNS)));
    }
    if count == 0 {
        return HeightKey::Empty {
            subtitle,
            metrics: host.last_seen.is_some(),
        };
    }
    let wrap_usage = width < basis(count, width) || host.gpus.iter().any(|gpu| gpu.index.len() > 1);
    if wrap_usage
        || host.gpus.iter().any(|gpu| {
            gpu.mig_enabled
                || gpu
                    .allocations
                    .as_ref()
                    .is_some_and(|owners| owners.len() > 1)
        })
    {
        return HeightKey::VariableGrid { wrap_usage };
    }
    HeightKey::Devices(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cards_height_key(host: &Snapshot) -> HeightKey {
        height_key(host, 1200., Mode::Cards, true)
    }

    #[test]
    fn stale_devices_keep_their_shared_height_below_the_error() {
        let mut host = crate::test_support::training();
        host.gpus[0].mig_enabled = false;
        let online = cards_height_key(&host);
        host.fail("connection closed by remote host".into());
        let stale = cards_height_key(&host);
        assert_eq!(stale, online);
        assert!(stale.separate_status());
    }

    #[test]
    fn wrapping_cells_share_only_the_header_and_metrics() {
        let mut host = crate::test_support::training();
        let mig = cards_height_key(&host);
        assert_eq!(mig.separate_grid(), Some(false));
        host.gpus[0].mig_enabled = false;
        assert_eq!(cards_height_key(&host), HeightKey::Devices(2));
        host.gpus[0]
            .allocations
            .as_mut()
            .unwrap()
            .push(crate::model::Allocation {
                user: "training-team-02".into(),
                mib: Some(100),
            });
        assert_eq!(cards_height_key(&host), mig);
        host.fail("offline".into());
        assert_eq!(cards_height_key(&host), mig);
        assert_eq!(
            height_key(&host, 1200., Mode::Overview, true),
            HeightKey::OverviewRows(1)
        );
    }

    #[test]
    fn narrow_grids_and_long_gpu_labels_keep_numeric_text_in_layout() {
        let mut host = crate::test_support::training();
        host.gpus[0].mig_enabled = false;
        assert_eq!(
            height_key(&host, 180., Mode::Cards, true).separate_grid(),
            Some(true)
        );
        host.gpus[0].index = "123".into();
        assert_eq!(cards_height_key(&host).separate_grid(), Some(true));
    }

    #[test]
    fn connecting_hosts_share_only_matching_headers_and_metrics() {
        let mut host = Snapshot::default();
        assert_eq!(
            height_key(&host, 1200., Mode::Cards, false),
            HeightKey::Connecting
        );
        let renamed = cards_height_key(&host);
        assert_ne!(renamed, HeightKey::Connecting);
        host.fail("SSH setup timed out".into());
        assert_eq!(cards_height_key(&host), renamed);
        assert!(height_key(&host, 1200., Mode::Cards, false).separate_status());
        host.last_seen = Some(time::OffsetDateTime::UNIX_EPOCH);
        assert_ne!(cards_height_key(&host), renamed);
    }

    #[test]
    fn empty_overview_measures_only_wrapping_messages() {
        let mut host = Snapshot {
            vendor_errors: vec![crate::model::Vendor::Nvidia],
            ..Default::default()
        };
        assert_eq!(
            height_key(&host, 1200., Mode::Overview, false),
            HeightKey::OverviewMessage
        );
        host.fail("offline".into());
        assert_eq!(
            height_key(&host, 1200., Mode::Overview, false),
            HeightKey::OverviewRows(0)
        );
    }

    #[test]
    fn columns_follow_the_card_container_not_the_window() {
        assert_eq!(columns(12, 1036.), 12);
        assert_eq!(columns(12, 392.), 4);
        assert_eq!(columns(8, 931.), 8);
        assert_eq!(columns(8, 930.), 4);
        assert_eq!(columns(8, 521.), 4);
        assert_eq!(columns(8, 520.), 2);
        assert_eq!(columns(4, 520.), 2);
        assert_eq!(columns(1, 520.), 1);
    }
}
