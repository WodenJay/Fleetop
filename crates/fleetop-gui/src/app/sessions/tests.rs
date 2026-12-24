use super::*;
use crate::app::{Totals, totals};

#[test]
fn invalid_settings_prevent_automatic_monitoring() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("layout.json");
    std::fs::write(&path, r#"{"hidden":false}"#).unwrap();
    let mut layout = Layout::open(Some(path));
    assert!(layout.error.is_some());
    Sessions::<()>::default().sync(&["private".into()], &mut layout, |_| {
        panic!("unexpected monitoring")
    });
}

#[test]
fn hiding_or_cancelling_only_disarms_that_host() {
    let mut sessions = Sessions::<()>::default();
    let mut layout = Layout::default();
    let aliases = ["a".into(), "b".into()];
    sessions.sync(&aliases, &mut layout, |_| ());
    sessions.set_alert("a", true);
    sessions.set_alert("b", true);
    layout.hidden.insert("a".into());
    sessions.sync(&aliases, &mut layout, |_| ());
    assert!(!sessions.alert_armed("a"));
    assert!(sessions.alert_armed("b"));
    sessions.set_alert("b", false);
    assert!(!sessions.alert_armed("b"));
}

#[test]
fn alerts_resume_only_on_servers_that_remain() {
    let mut old = Sessions::<()>::default();
    let mut layout = Layout::default();
    old.sync(&["a".into(), "b".into()], &mut layout, |_| ());
    old.set_alert("a", true);
    old.set_alert("b", true);
    let mut new = Sessions::<()>::default();
    new.sync(&["b".into(), "c".into()], &mut layout, |_| ());
    new.resume_alerts(old.armed_alerts());
    assert_eq!(new.armed_alerts(), ["b"]);
}

fn desktop() -> Snapshot {
    let mut host = crate::monitor::sample_frame(
        b"@fleetop:gpu
0,A100,0,80,81920
@fleetop:gpu-status 0
@fleetop:process
gpu 0
job 0 42 48
job 0 43 32
ps 42 root 0 180
ps 43 root 0 90
args 42 1 586f7267003a3000
args 43 2 586f7267003a3000
@fleetop:end
",
    );
    host.alias = "lab".into();
    host
}

#[test]
fn ignoring_an_exact_command_updates_all_matches_and_alerts() {
    let mut sessions = Sessions::<()>::default();
    let mut layout = Layout::default();
    sessions.sync(&["lab".into()], &mut layout, |_| ());
    let host = desktop();
    let rule =
        crate::settings::IgnoreRule::from_process(&host.processes.as_ref().unwrap()[0]).unwrap();
    sessions.update(&mut layout, "lab", Ok(host));
    sessions.set_alert("lab", true);
    sessions.set_ignored(&mut layout, "lab", &rule, true);
    let host = sessions.hosts().next().unwrap();
    assert_eq!(host.free_gpus(), 1);
    assert_eq!(host.gpus[0].memory.used_mib, Some(80));
    assert!(host.gpus[0].allocations.is_empty());
    assert!(host.processes.as_ref().unwrap().is_empty());
    assert_eq!(host.ignored_processes.len(), 2);

    let mut active = desktop();
    active.gpus[0].utilization = Some(1);
    sessions.update(&mut layout, "lab", Ok(active));
    assert_eq!(sessions.hosts().next().unwrap().gpus_in_use(), 1);
    let mut incomplete = desktop();
    incomplete.gpus[0].processes_complete = false;
    sessions.update(&mut layout, "lab", Ok(incomplete));
    assert_eq!(sessions.hosts().next().unwrap().free_gpus(), 0);
    assert!(
        !sessions
            .update(&mut layout, "lab", Ok(desktop()))
            .alert_fired
    );
    assert!(
        sessions
            .update(&mut layout, "lab", Ok(desktop()))
            .alert_fired
    );
    sessions.set_ignored(&mut layout, "lab", &rule, false);
    let host = sessions.hosts().next().unwrap();
    assert_eq!(host.free_gpus(), 0);
    assert_eq!(host.gpus[0].allocations[0].mib, Some(80));
    assert_eq!(host.processes.as_ref().unwrap().len(), 2);
}

#[test]
fn server_alert_requires_two_live_free_samples_even_across_vendors() {
    let mut sessions = Sessions::<()>::default();
    let mut layout = Layout::default();
    sessions.sync(&["train".into()], &mut layout, |_| ());
    let sample = |vendor: &str, utilization: &str, processes: &str| {
        crate::monitor::sample_frame(format!(
            "@fleetop:gpu\n@fleetop:source {vendor}\n0,model,{utilization},-,-\n@fleetop:gpu-status 0\n@fleetop:process\n{processes}\n@fleetop:end\n"
        ).as_bytes())
    };
    let free = || sample("tpu", "-", "gpu 0");
    let mut stale = free();
    stale.fail("offline".into());
    sessions.set_alert("train", true);
    for interruption in [
        Ok(sample("tpu", "0", "")),
        Ok(sample("tpu", "-", "job 0 42 -")),
        Ok(sample("nvidia", "1", "gpu 0")),
        Ok(stale),
        Err("offline".into()),
    ] {
        for reading in [Ok(free()), interruption] {
            assert!(!sessions.update(&mut layout, "train", reading).alert_fired);
            assert!(sessions.alert_armed("train"));
        }
    }
    let nvidia = sample("nvidia", "0", "gpu 0");
    assert!(
        !sessions
            .update(&mut layout, "train", Ok(nvidia))
            .alert_fired
    );
    assert!(
        sessions
            .update(&mut layout, "train", Ok(free()))
            .alert_fired
    );
    assert!(!sessions.alert_armed("train"));
    assert!(
        !sessions
            .update(&mut layout, "train", Ok(free()))
            .alert_fired
    );
}

#[test]
fn hidden_sessions_stop_and_stay_stopped_until_restored() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("layout.json");
    let aliases = ["train".into(), "eval".into()];
    let mut sessions = Sessions::default();
    let mut layout = Layout::open(Some(path.clone()));
    layout.place("train", crate::settings::PINNED, None);
    layout.rename("train", "Lab GPU");
    let (started, events) = async_channel::unbounded();
    let start = |alias: &str| {
        let (tx, rx) = async_channel::bounded::<()>(1);
        started.try_send((alias.to_owned(), rx)).unwrap();
        tx
    };
    sessions.sync(&aliases, &mut layout, start);
    let (_, train) = events.try_recv().unwrap();
    let (_, eval) = events.try_recv().unwrap();
    sessions.update(&mut layout, "train", Err("offline".into()));
    layout.hidden.insert("train".into());
    sessions.sync(&aliases, &mut layout, start);
    assert!(train.is_closed());
    assert!(!eval.is_closed());
    assert_eq!(sessions.sections.iter().flat_map(|s| &s.hosts).count(), 1);
    layout.save();
    let mut layout = Layout::open(Some(path));
    sessions = Sessions::default();
    sessions.sync(&aliases, &mut layout, start);
    assert_eq!(events.try_recv().unwrap().0, "eval");
    assert!(events.is_empty());
    layout.hidden.remove("train");
    sessions.sync(&aliases, &mut layout, start);
    assert_eq!(events.try_recv().unwrap().0, "train");
    assert_eq!(sessions.sections[0].hosts[0].alias, "train");
    assert_eq!(layout.display_name("train"), "Lab GPU");
}

#[test]
fn vendor_totals_keep_busy_and_unknown_devices_but_omit_absent_vendors() {
    use crate::{app::Counts, model::Vendor};
    let host = crate::monitor::sample_frame(
        b"@fleetop:gpu
0,H100,0,0,81920
@fleetop:gpu-status 0
@fleetop:process
gpu 0
@fleetop:source amd
0,MI300X,0,-,-
@fleetop:gpu-status 0
@fleetop:process
job 0 42 -
job 0 43 -
job 0 44 -
ps 42 lee 1 30
ps 43 sam 2 40
ps 44 lee 0 10
@fleetop:source tpu
0,v4,-,-,-
1,v4,-,-,-
@fleetop:gpu-status 0
@fleetop:process
gpu 1
@fleetop:end
",
    );
    assert_eq!(
        totals([&host].into_iter()).vendors,
        [
            (
                Vendor::Nvidia,
                Counts {
                    devices: 1,
                    free: 1,
                    mine: 0
                }
            ),
            (
                Vendor::Amd,
                Counts {
                    devices: 1,
                    free: 0,
                    mine: 1
                }
            ),
            (
                Vendor::Tpu,
                Counts {
                    devices: 2,
                    free: 1,
                    mine: 0
                }
            ),
        ]
        .into()
    );
}

#[test]
fn totals_follow_shared_devices_outages_and_visibility() {
    let mut layout = Layout::default();
    let aliases = ["lab-a100-01".into(), "titan".into()];
    let mut sessions = Sessions::default();
    sessions.sync(&aliases, &mut layout, |_| ());
    let mut shared = crate::test_support::training();
    for user in ["lee", "sam"] {
        shared.gpus[0].allocations.push(crate::model::Allocation {
            user: user.into(),
            mib: Some(1),
        });
    }
    sessions.update(&mut layout, &aliases[0], Ok(shared));
    let live = Totals {
        online: 1,
        vendors: [(
            crate::model::Vendor::Nvidia,
            crate::app::Counts {
                devices: 2,
                free: 0,
                mine: 2,
            },
        )]
        .into(),
        unreachable: 0,
    };
    assert_eq!(totals(sessions.hosts()), live);
    sessions.update(&mut layout, &aliases[0], Err("offline".into()));
    assert_eq!(
        totals(sessions.hosts()),
        Totals {
            unreachable: 1,
            ..Default::default()
        }
    );
    sessions.update(
        &mut layout,
        &aliases[0],
        Ok(crate::test_support::training()),
    );
    assert_eq!(totals(sessions.hosts()), live);
    let mut finished = crate::test_support::training();
    finished.processes = Some(vec![]);
    for gpu in &mut finished.gpus {
        gpu.allocations.clear();
        gpu.has_jobs = false;
    }
    finished.gpus[0].utilization = Some(0);
    finished.gpus[1].utilization = None;
    sessions.update(&mut layout, &aliases[0], Ok(finished));
    assert_eq!(
        totals(sessions.hosts()),
        Totals {
            vendors: [(
                crate::model::Vendor::Nvidia,
                crate::app::Counts {
                    devices: 2,
                    free: 2,
                    mine: 0
                }
            )]
            .into(),
            ..live
        }
    );
    sessions.update(&mut layout, &aliases[0], Err("offline".into()));
    assert!(totals(sessions.hosts()).vendors.is_empty());
    layout.hidden.insert(aliases[0].clone());
    sessions.sync(&aliases, &mut layout, |_| ());
    assert_eq!(totals(sessions.hosts()), Totals::default());
}

#[test]
fn only_two_retries_are_scheduled_per_outage() {
    let mut layout = Layout::default();
    let host = crate::test_support::training();
    let alias = host.alias.clone();
    let mut sessions = Sessions::<()> {
        sections: layout.regroup(vec![host]),
        ..Default::default()
    };
    let failure = || Err("offline".into());
    for _ in 0..2 {
        let now = Instant::now();
        let retry = sessions
            .update(&mut layout, &alias, failure())
            .retry_at
            .unwrap();
        assert!(retry >= now + Duration::from_secs(30));
        assert!(retry <= Instant::now() + Duration::from_secs(30));
    }
    assert!(
        sessions
            .update(&mut layout, &alias, failure())
            .retry_at
            .is_none()
    );
    sessions.update(&mut layout, &alias, Ok(crate::test_support::training()));
    assert!(
        sessions
            .update(&mut layout, &alias, failure())
            .retry_at
            .is_some()
    );
}

#[test]
fn outages_keep_only_the_failed_alias_stale_until_its_next_frame() {
    let mut layout = Layout::default();
    let mut sessions = Sessions::<()> {
        sections: layout.regroup(vec![
            Snapshot {
                alias: "a".into(),
                ..Default::default()
            },
            Snapshot {
                alias: "b".into(),
                ..Default::default()
            },
        ]),
        ..Default::default()
    };
    let failure = || Err("Permission denied".into());
    let sample = |alias: &str, percent| {
        Ok(Snapshot {
            alias: alias.into(),
            last_seen: Some(time::OffsetDateTime::UNIX_EPOCH),
            cpu_percent: Some(percent),
            ..Default::default()
        })
    };
    sessions.update(&mut layout, "a", failure());
    let initial = &sessions.sections.last().unwrap().hosts[0];
    assert_eq!(initial.failure.as_ref().unwrap().error, "Permission denied");
    assert!(initial.last_seen.is_none());
    sessions.update(&mut layout, "a", sample("a", 42));
    sessions.update(&mut layout, "a", failure());
    sessions.update(&mut layout, "b", sample("b", 60));
    let offline = sessions.sections.last().unwrap();
    assert_eq!(offline.name, crate::settings::UNREACHABLE);
    assert_eq!(offline.hosts[0].cpu_percent, Some(42));
    assert_eq!(
        offline.hosts[0].last_seen,
        Some(time::OffsetDateTime::UNIX_EPOCH)
    );
    let live: Vec<_> = sessions
        .sections
        .iter()
        .flat_map(|s| &s.hosts)
        .filter(|h| h.live())
        .map(|h| h.cpu_percent)
        .collect();
    assert_eq!(live, [Some(60)]);
    sessions.update(&mut layout, "a", sample("a", 28));
    let recovered = &sessions.sections[1].hosts[0];
    assert!(recovered.live());
    assert_eq!(recovered.cpu_percent, Some(28));
    assert_eq!(
        recovered
            .cpu_history
            .iter()
            .map(|s| s.value)
            .collect::<Vec<_>>(),
        [Some(42.), None, Some(28.)]
    );
    assert_eq!(sessions.sections.len(), 2);
}

#[test]
fn charts_retain_sixty_seconds_by_device_across_missing_readings() {
    use crate::model::{Gpu, Memory};
    let mut layout = Layout::default();
    let mut sessions = Sessions::<()> {
        sections: layout.regroup(vec![Snapshot {
            alias: "lab".into(),
            ..Default::default()
        }]),
        ..Default::default()
    };
    for t in (0..=62).chain([65]) {
        let mut gpus = vec![Gpu {
            id: crate::model::DeviceId {
                physical: "1".into(),
                ..Default::default()
            },
            index: "1".into(),
            utilization: Some(90),
            ..Default::default()
        }];
        if t != 61 {
            gpus.push(Gpu {
                id: crate::model::DeviceId {
                    physical: "2".into(),
                    ..Default::default()
                },
                index: "2".into(),
                utilization: Some(t),
                memory: Memory {
                    used_mib: (t != 62).then_some(500),
                    total_mib: Some(2000),
                },
                ..Default::default()
            });
        }
        if t == 65 {
            gpus.reverse();
        }
        sessions.update(
            &mut layout,
            "lab",
            Ok(Snapshot {
                alias: "lab".into(),
                last_seen: Some(time::OffsetDateTime::from_unix_timestamp(t.into()).unwrap()),
                cpu_percent: Some(t),
                gpus,
                ..Default::default()
            }),
        );
    }
    let host = sessions
        .sections
        .iter()
        .flat_map(|s| &s.hosts)
        .next()
        .unwrap();
    assert_eq!(host.cpu_history.len(), 58);
    assert_eq!(host.cpu_history[0].value, Some(6.));
    let device = &host.gpus[0];
    assert_eq!(
        device.utilization_history[54..]
            .iter()
            .map(|s| s.value)
            .collect::<Vec<_>>(),
        [Some(60.), None, Some(62.), Some(65.)]
    );
    assert_eq!(
        device.memory_history[54..]
            .iter()
            .map(|s| s.value)
            .collect::<Vec<_>>(),
        [Some(25.), None, None, Some(25.)]
    );
    assert_eq!(host.gpus[1].utilization_history[55].value, Some(90.));
}

#[test]
fn readings_follow_alias_across_reordering_without_restoring_hidden_hosts() {
    let mut sessions = Sessions::<()> {
        sections: vec![crate::test_support::section()],
        ..Default::default()
    };
    sessions.sections[0].hosts.reverse();
    sessions.sections[0].collapsed = true;
    let alias = sessions.sections[0].hosts[1].alias.clone();
    let count = sessions.sections[0].hosts.len();
    let mut layout = Layout::default();
    for name in [alias.as_str(), "hidden"] {
        sessions.update(
            &mut layout,
            name,
            Ok(Snapshot {
                alias: name.to_owned(),
                ssh_user: "new-login".into(),
                ..Default::default()
            }),
        );
    }
    assert!(sessions.sections[0].collapsed);
    assert_eq!(sessions.sections[0].hosts[1].ssh_user, "new-login");
    assert_eq!(sessions.sections[0].hosts.len(), count);
    assert!(
        !sessions
            .sections
            .iter()
            .flat_map(|s| &s.hosts)
            .any(|h| h.alias == "hidden")
    );
}

#[test]
fn regrouping_does_not_restart_an_exhausted_session() {
    let mut sessions = Sessions::default();
    let mut layout = Layout::default();
    let aliases = ["lab".into()];
    let starts = std::cell::Cell::new(0);
    let start = |_: &str| starts.set(starts.get() + 1);
    sessions.sync(&aliases, &mut layout, start);
    for _ in 0..3 {
        sessions.update(&mut layout, "lab", Err("offline".into()));
    }
    layout.place("lab", crate::settings::PINNED, None);
    sessions.sync(&aliases, &mut layout, start);
    assert_eq!(starts.get(), 1);
    assert!(sessions.retry("lab", start));
    assert!(!sessions.retry("lab", start));
    assert_eq!(starts.get(), 2);
    assert!(
        sessions
            .update(&mut layout, "lab", Err("offline".into()))
            .retry_at
            .is_some()
    );
}

#[test]
fn reconnect_all_restarts_only_failed_hosts_not_mid_attempt() {
    let mut sessions = Sessions::default();
    let mut layout = Layout::default();
    let aliases = ["waiting", "exhausted", "connecting", "live"].map(String::from);
    sessions.sync(&aliases, &mut layout, |_| ());
    sessions.update(&mut layout, "waiting", Err("offline".into()));
    for _ in 0..3 {
        sessions.update(&mut layout, "exhausted", Err("offline".into()));
    }
    sessions.update(
        &mut layout,
        "live",
        Ok(Snapshot {
            alias: "live".into(),
            last_seen: Some(time::OffsetDateTime::now_utc()),
            ..Default::default()
        }),
    );
    assert!(sessions.can_retry_any());
    let mut started = Vec::new();
    sessions.retry_all(|alias| started.push(alias.to_owned()));
    started.sort();
    assert_eq!(started, ["exhausted", "waiting"]);
    assert!(!sessions.can_retry_any());
    // An exhausted host can auto-retry again after reconnecting.
    assert!(
        sessions
            .update(&mut layout, "exhausted", Err("offline".into()))
            .retry_at
            .is_some()
    );
}
