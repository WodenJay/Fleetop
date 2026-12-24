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
fn replacing_a_dashboard_retains_only_visible_alerts_and_shared_history() {
    let mut sessions = Sessions::default();
    let mut layout = Layout::default();
    let mut train = Snapshot::default();
    train.observe(crate::test_support::training());
    train.observe(crate::test_support::training());
    let alias = train.alias.clone();
    sessions.replace(vec![train.clone()], &mut layout);
    sessions.resume_alerts(vec![alias.clone(), "removed".into()]);
    assert_eq!(sessions.armed_alerts(), [alias.as_str()]);
    layout.place(&alias, crate::settings::PINNED, None);
    sessions.replace(vec![train.clone()], &mut layout);
    assert_eq!(sessions.sections()[0].hosts[0].cpu_history.len(), 2);
    assert_eq!(totals(sessions.hosts()).online, 1);
    train.fail("offline".into());
    sessions.replace(vec![train], &mut layout);
    assert_eq!(
        totals(sessions.hosts()),
        Totals {
            unreachable: 1,
            ..Default::default()
        }
    );
    assert!(sessions.can_retry_any());
    assert!(sessions.alert_armed(&alias));
    sessions.replace(vec![], &mut layout);
    assert!(!sessions.alert_armed(&alias));
    assert_eq!(totals(sessions.hosts()), Totals::default());
}

#[test]
fn repeated_frames_never_confirm_availability() {
    let mut sessions = Sessions::default();
    let mut layout = Layout::default();
    let start = time::OffsetDateTime::now_utc() - time::Duration::milliseconds(700);
    let free = |tick: i64| {
        let mut host = crate::monitor::sample_frame(b"@fleetop:gpu\n0,H100,0,0,81920\n@fleetop:gpu-status 0\n@fleetop:process\ngpu 0\n@fleetop:end\n");
        host.last_seen = Some(start + time::Duration::milliseconds(tick * 100));
        vec![host]
    };
    sessions.replace(free(1), &mut layout);
    sessions.set_alert("train", true);
    for time in [1, 1, 2, 2] {
        assert!(!sessions.replace(free(time), &mut layout));
    }
    let mut stale = free(2);
    stale[0].fail("offline".into());
    assert!(!sessions.replace(stale, &mut layout));
    assert!(!sessions.replace(free(3), &mut layout));
    sessions.reset_confirmation("train");
    assert!(!sessions.replace(free(4), &mut layout));
    sessions.begin_run(2);
    assert!(sessions.alert_armed("train"));
    assert!(!sessions.replace(free(5), &mut layout));
    sessions.begin_run(2);
    assert!(sessions.replace(free(6), &mut layout));
    assert!(!sessions.alert_armed("train"));
}
