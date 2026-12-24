use super::*;
use crate::app::{Totals, totals};

#[test]
fn invalid_settings_prevent_attachment() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("layout.json");
    std::fs::write(&path, r#"{"hidden":false}"#).unwrap();
    let mut layout = Layout::open(Some(path));
    assert!(!layout.attach());
    assert!(layout.error.is_some());
}

#[test]
fn replacing_a_dashboard_retains_shared_history() {
    let mut sessions = Sessions::default();
    let mut layout = Layout::default();
    let mut train = Snapshot::default();
    train.observe(crate::test_support::training());
    train.observe(crate::test_support::training());
    layout.place(&train.alias, crate::settings::PINNED, None);
    sessions.sections = layout.regroup(vec![train.clone()]);
    assert_eq!(sessions.sections()[0].hosts[0].cpu_history.len(), 2);
    assert_eq!(totals(sessions.hosts()).online, 1);
    train.fail("offline".into());
    sessions.sections = layout.regroup(vec![train]);
    assert_eq!(
        totals(sessions.hosts()),
        Totals {
            unreachable: 1,
            ..Default::default()
        }
    );
    assert!(sessions.can_retry_any());
    sessions.sections = layout.regroup(vec![]);
    assert_eq!(totals(sessions.hosts()), Totals::default());
}
