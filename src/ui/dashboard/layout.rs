use crate::model::Snapshot;

pub fn columns(devices: usize, container_width: f32) -> usize {
    match devices {
        4 | 8 if container_width <= 520. => 2,
        8 if container_width <= 930. => 4,
        n => n.max(1),
    }
}

pub(super) fn basis(count: usize, width: f32) -> f32 {
    let cols = columns(count, width);
    92. * cols as f32 + 6. * (cols - 1) as f32 + 26.
}

pub(super) fn usage_can_wrap(host: &Snapshot, width: f32) -> bool {
    width < basis(host.gpus.len(), width) || host.gpus.iter().any(|gpu| gpu.index >= 10)
}

// Only the invariant part of a card is shared within a dashboard frame.
// Status text and wrapping grids need the width that flex assigns each host.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum HeightKey {
    Connecting,
    Shared(usize),
    VariableGrid,
    Empty { subtitle: bool, metrics: bool },
}

pub(super) fn height_key(
    host: &Snapshot,
    width: f32,
    overview: bool,
    subtitle: bool,
) -> Option<HeightKey> {
    let count = host.gpus.len();
    if count == 0
        && (overview || !subtitle)
        && host.last_seen.is_none()
        && host.failure.is_none()
        && host.gpu_issue.is_none()
    {
        return Some(HeightKey::Connecting);
    }
    if overview {
        return (count > 0).then_some(HeightKey::Shared(
            count.div_ceil(usize::from(super::overview::GPU_COLUMNS)),
        ));
    }
    if count == 0 {
        return Some(HeightKey::Empty {
            subtitle,
            metrics: host.last_seen.is_some(),
        });
    }
    if usage_can_wrap(host, width)
        || host.gpus.iter().any(|gpu| {
            gpu.mig_enabled
                || gpu
                    .allocations
                    .as_ref()
                    .is_some_and(|owners| owners.len() > 1)
        })
    {
        return Some(HeightKey::VariableGrid);
    }
    Some(HeightKey::Shared(count))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cards(host: &Snapshot) -> HeightKey {
        height_key(host, 1200., false, true).unwrap()
    }

    #[test]
    fn stale_devices_keep_their_shared_height_below_the_error() {
        let mut host = crate::test_support::training();
        host.gpus[0].mig_enabled = false;
        let online = cards(&host);
        host.fail("connection closed by remote host".into());
        assert_eq!(cards(&host), online);
    }

    #[test]
    fn wrapping_cells_share_only_the_header_and_metrics() {
        let mut host = crate::test_support::training();
        assert_eq!(cards(&host), HeightKey::VariableGrid);
        host.gpus[0].mig_enabled = false;
        assert_eq!(cards(&host), HeightKey::Shared(2));
        host.gpus[0]
            .allocations
            .as_mut()
            .unwrap()
            .push(crate::model::Allocation {
                user: "training-team-02".into(),
                mib: 100,
            });
        assert_eq!(cards(&host), HeightKey::VariableGrid);
        host.fail("offline".into());
        assert_eq!(cards(&host), HeightKey::VariableGrid);
        assert_eq!(
            height_key(&host, 1200., true, true),
            Some(HeightKey::Shared(1))
        );
    }

    #[test]
    fn narrow_grids_keep_numeric_labels_in_layout() {
        let host = crate::test_support::training();
        assert!(!usage_can_wrap(&host, 1200.));
        assert!(usage_can_wrap(&host, 180.));
    }

    #[test]
    fn long_gpu_labels_use_their_assigned_card_width() {
        let mut host = crate::test_support::training();
        host.gpus[0].mig_enabled = false;
        host.gpus[0].index = 123;
        assert_eq!(cards(&host), HeightKey::VariableGrid);
    }

    #[test]
    fn only_an_unrenamed_initial_connection_has_a_uniform_placeholder() {
        let mut host = Snapshot::default();
        assert_eq!(
            height_key(&host, 1200., false, false),
            Some(HeightKey::Connecting)
        );
        host.fail("permission denied".into());
        assert_ne!(
            height_key(&host, 1200., false, false),
            Some(HeightKey::Connecting)
        );
    }

    #[test]
    fn connecting_hosts_share_only_matching_headers_and_metrics() {
        let mut host = Snapshot::default();
        let connecting = cards(&host);
        assert_ne!(Some(connecting), height_key(&host, 1200., false, false));
        host.fail("SSH setup timed out".into());
        assert_eq!(cards(&host), connecting);
        assert!(height_key(&host, 1200., true, false).is_none());
        host.last_seen = Some(time::OffsetDateTime::UNIX_EPOCH);
        assert_ne!(cards(&host), connecting);
    }

    #[test]
    fn columns_follow_the_card_container_not_the_window() {
        assert_eq!(columns(8, 931.), 8);
        assert_eq!(columns(8, 930.), 4);
        assert_eq!(columns(8, 521.), 4);
        assert_eq!(columns(8, 520.), 2);
        assert_eq!(columns(4, 520.), 2);
        assert_eq!(columns(1, 520.), 1);
    }
}
