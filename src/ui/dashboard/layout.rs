pub fn columns(devices: usize, container_width: f32) -> usize {
    match devices {
        4 | 8 if container_width <= 520. => 2,
        8 if container_width <= 930. => 4,
        n => n.max(1),
    }
}

// Within one dashboard frame the width, mode and scale are fixed. A single
// owner chip truncates; multiple owners, MIG labels and errors can wrap.
pub(super) fn height_key(host: &crate::model::Snapshot, overview: bool) -> Option<usize> {
    let count = host.gpus.len();
    if count == 0 {
        return (host.last_seen.is_none() && host.failure.is_none() && host.gpu_issue.is_none())
            .then_some(0);
    }
    if overview {
        return Some(count.div_ceil(usize::from(super::overview::GPU_COLUMNS)));
    }
    (host.live()
        && host.gpu_issue.is_none()
        && host.gpus.iter().all(|gpu| {
            gpu.index < 10
                && !gpu.mig_enabled
                && gpu
                    .allocations
                    .as_ref()
                    .is_none_or(|owners| owners.len() <= 1)
        }))
    .then_some(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_gpu_labels_use_their_assigned_card_width() {
        let mut host = crate::test_support::training();
        host.gpus[0].mig_enabled = false;
        host.gpus[0].index = 123;
        assert!(height_key(&host, false).is_none());
    }

    #[test]
    fn connecting_hosts_can_share_a_slot_until_an_error_arrives() {
        let mut host = crate::model::Snapshot::default();
        assert!(height_key(&host, false).is_some());
        host.fail("SSH setup timed out".into());
        assert!(height_key(&host, false).is_none());
    }

    #[test]
    fn only_share_heights_when_contents_cannot_wrap() {
        let mut host = crate::test_support::training();
        assert!(height_key(&host, true).is_some());
        assert!(height_key(&host, false).is_none()); // MIG label
        host.gpus[0].mig_enabled = false;
        assert!(height_key(&host, false).is_some());
        host.gpus[0]
            .allocations
            .as_mut()
            .unwrap()
            .push(crate::model::Allocation {
                user: "another".into(),
                mib: 1,
            });
        assert!(height_key(&host, false).is_none());
        assert!(height_key(&host, true).is_some());
        host.fail("a long SSH error".into());
        assert!(height_key(&host, false).is_none());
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
