use fleetop_core::{
    model::{IgnoreRule, Occupancy, Snapshot, Vendor},
    monitor,
    summary::{available_gpus, totals},
};

fn sample(frame: &[u8]) -> Snapshot {
    let (tx, rx) = async_channel::unbounded();
    futures_lite::future::block_on(monitor::stream("lab", "lee", frame, tx)).unwrap();
    rx.try_recv().unwrap()
}

#[test]
fn stale_or_disconnected_samples_cannot_prove_availability() {
    let mut host = sample(b"@fleetop:gpu\n0,H100,0,0,81920\n@fleetop:gpu-status 0\n@fleetop:process\ngpu 0\n@fleetop:end\n");
    let seen = host.last_seen.unwrap();
    let boundary = seen + time::Duration::seconds(15);
    assert!(host.live_at(boundary));
    assert!(!host.live_at(boundary + time::Duration::NANOSECOND));
    let mut alert = fleetop_core::model::Confirmation::default();
    assert!(!alert.observe(Some(&host)));
    let next = seen + time::Duration::seconds(10);
    host.last_seen = Some(next);
    assert!(alert.observe_at(Some(&host), next));
    host.last_seen = Some(seen - time::Duration::seconds(16));
    assert_eq!(host.free_gpus(), 0);
    assert!(totals([&host].into_iter()).vendors.is_empty());
    assert!(available_gpus([&host]).is_none());
    assert!(!alert.observe(Some(&host)));
    host.last_seen = Some(seen + time::Duration::NANOSECOND);
    assert!(!alert.observe_at(Some(&host), boundary));
    let later = seen + time::Duration::seconds(16);
    host.last_seen = Some(later);
    assert!(!alert.observe_at(Some(&host), later));
    host.fail("disconnected".into());
    assert!(!host.live_at(later));
}

#[test]
fn abandoned_frame_starts_a_new_pair_of_live_snapshots() {
    let mut host = sample(b"@fleetop:gpu\n0,H100,0,0,81920\n@fleetop:gpu-status 0\n@fleetop:process\ngpu 0\n@fleetop:end\n");
    let mut confirmation = fleetop_core::model::Confirmation::default();
    let start = host.last_seen.unwrap();
    for (seconds, interrupted, confirmed) in
        [(0, false, false), (5, true, false), (10, false, true)]
    {
        let now = start + time::Duration::seconds(seconds);
        host.last_seen = Some(now);
        host.after_incomplete_frame = interrupted;
        assert_eq!(confirmation.observe_at(Some(&host), now), confirmed);
    }
}

#[test]
fn resume_publishes_only_the_latest_sample_with_adjacent_rates_and_trends() {
    let frames = b"@fleetop:trend 90000000000 22000
@fleetop:gpu
0,T4,10,100,1000
@fleetop:gpu-status 0
@fleetop:system
cpu 0 0 0 0 0 0 0 0
@fleetop:end
@fleetop:trend 90000000000 12000
@fleetop:gpu
0,T4,20,200,1000
@fleetop:gpu-status 0
@fleetop:system
cpu 10 0 0 90 0 0 0 0
cpu0 20 0 0 80 0 0 0 0
clock 100 10
task 42 - 1 200 0 -
@fleetop:end
@fleetop:deferred 90000000000 2000
@fleetop:gpu
0,T4,30,400,1000
@fleetop:gpu-status 0
@fleetop:system
cpu 60 0 0 140 0 0 0 0
cpu0 90 0 0 110 0 0 0 0
clock 100 20
task 42 lee 1 450 0 train
@fleetop:end\n";
    let (tx, rx) = async_channel::unbounded();
    futures_lite::future::block_on(monitor::stream("lab", "lee", &frames[..], tx)).unwrap();
    let host = rx.try_recv().unwrap();
    assert!(rx.try_recv().is_err());
    assert_eq!(host.last_seen.unwrap().unix_timestamp(), 88);
    assert_eq!(host.cpu_percent, Some(50));
    assert_eq!(host.cpu.logical[0].percent, Some(70));
    assert_eq!(host.cpu.processes.unwrap()[0].percent, Some(25.));
    assert_eq!(host.cpu_history[1].value, Some(10.));
    assert_eq!(host.gpus[0].utilization_history[0].at.unix_timestamp(), 68);
    assert_eq!(host.gpus[0].memory_history[1].value, Some(20.));
}

#[test]
fn trends_keep_real_gaps_and_follow_physical_devices_for_sixty_seconds() {
    use fleetop_core::model::{DeviceId, Gpu, Memory};
    let mut host = Snapshot::default();
    for t in (0..=62).chain([65]) {
        let mut gpus = vec![Gpu {
            utilization: Some(90),
            ..Default::default()
        }];
        if t != 61 {
            gpus.push(Gpu {
                id: DeviceId {
                    physical: "2".into(),
                    ..Default::default()
                },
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
        host.observe(Snapshot {
            last_seen: Some(time::OffsetDateTime::from_unix_timestamp(t.into()).unwrap()),
            cpu_percent: Some(t),
            gpus,
            ..Default::default()
        });
    }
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
fn rules_change_personal_counts_and_share_only_for_exact_arguments_and_user() {
    let mut host = sample(
        b"@fleetop:gpu
0,H100,0,80,81920
1,H100,0,30,81920
2,H100,0,10,81920
@fleetop:gpu-status 0
@fleetop:process
gpu 0
gpu 1
gpu 2
job 0 1 80
job 1 2 30
job 2 3 10
ps 1 lee 0 100
ps 2 lee 0 20
ps 3 sam 0 60
args 1 1 780061006200
args 2 2 780061206200
args 3 3 780061006200
@fleetop:end
",
    );
    let rule = IgnoreRule::from_process(&host.processes.as_ref().unwrap()[0]).unwrap();
    assert_eq!(totals([&host].into_iter()).nvidia().mine, 2);
    let id = host.gpus[0].id.clone();
    assert_eq!(host.oldest_runtime_secs(&id, "lee"), Some(100));
    host.apply_rules(&[rule]);
    assert_eq!(host.oldest_runtime_secs(&id, "lee"), None);
    let (memory, users) = host.device_memory();
    assert_eq!(memory.used_mib, Some(120));
    assert_eq!(users[&Some("lee")], 30);
    assert_eq!(users[&None], 80);
    assert_eq!(totals([&host].into_iter()).nvidia().mine, 1);
    assert_eq!(
        available_gpus([&host]).as_deref(),
        Some("Available GPU: lab: GPU0")
    );
    assert_eq!(
        host.gpus[0].memory_by_user().collect::<Vec<_>>(),
        [(None, 80)]
    );
    host.apply_rules(&[]);
    assert_eq!(available_gpus([&host]), None);
}

#[test]
fn restricted_job_list_on_one_device_does_not_hide_a_confirmed_free_sibling() {
    let host = sample(
        b"@fleetop:gpu
0,T4,0,0,16384,Disabled,GPU-a
1,T4,0,0,16384,Disabled,GPU-b
@fleetop:gpu-status 0
@fleetop:process
gpu GPU-a
query-failed denied GPU-b
@fleetop:end\n",
    );
    assert_eq!(host.free_gpus(), 1);
    assert_eq!(host.gpus[1].occupancy(), Occupancy::Unknown);
    assert!(host.processes.is_none());
    assert_eq!(
        host.diagnostics[0].message(),
        "NVIDIA 1 processes: permission denied"
    );
}

#[test]
fn anonymous_jobs_can_contradict_named_attribution_without_erasing_work() {
    let host = sample(
        b"@fleetop:gpu
0,T4,0,80,16384
1,T4,0,-,16384
@fleetop:gpu-status 0
@fleetop:process
job 0 42 70
job 0 43 40
job 1 42 -
ps 42 lee 0 12
@fleetop:end\n",
    );
    assert_eq!(host.gpus_used_by_login(), 2);
    assert_eq!(host.gpus[0].allocations[0].mib, None);
    assert_eq!(host.gpus[1].allocations[0].mib, None);
    assert_eq!(
        host.gpus[0].memory_by_user().collect::<Vec<_>>(),
        [(None, 80)]
    );
    assert!(host.gpus[1].memory_by_user().next().is_none());
    assert_eq!(host.processes.unwrap()[0].devices[0].mib, Some(70));
}

#[test]
fn mixed_measurements_keep_healthy_capacity_and_safe_reasons_until_recovery() {
    let mut host = sample(
        b"@fleetop:gpu
0,T4,0,0,16384
@fleetop:gpu-status 0
@fleetop:process
gpu 0
@fleetop:conditions
0,broken,0,70,[Not Supported],-,100
@fleetop:source amd
0,MI250,-,-,65536
@fleetop:gpu-status 0
@fleetop:process
query-failed denied
@fleetop:source ascend
secret server details
@fleetop:gpu-status 137
@fleetop:source tpu
@fleetop:gpu-status 127
@fleetop:system
cores 8
@fleetop:end\n",
    );
    assert_eq!(host.cores, Some(8));
    assert_eq!(host.gpus[0].power_w, Some(0.));
    assert_eq!(totals([&host].into_iter()).nvidia().free, 1);
    assert!(host.processes.is_none());
    let messages = host
        .diagnostics
        .iter()
        .map(|d| d.message())
        .collect::<Vec<_>>();
    for expected in [
        "NVIDIA 0 temperature: invalid response",
        "NVIDIA 0 fan: unsupported",
        "AMD processes: permission denied",
        "Ascend inventory: timed out",
        "TPU inventory: tool absent",
    ] {
        assert!(messages.iter().any(|s| s == expected), "{messages:?}");
    }
    assert!(!messages.join(" ").contains("secret"));
    host.observe(sample(b"@fleetop:gpu\n0,T4,0,0,16384\n@fleetop:gpu-status 0\n@fleetop:process\ngpu 0\n@fleetop:end\n"));
    assert!(host.diagnostics.is_empty());
    assert_eq!(host.gpus.len(), 1);
    assert!(host.processes.unwrap().is_empty());
}

#[test]
fn partial_frame_preserves_healthy_devices_and_diagnostics() {
    let frame = b"@fleetop:gpu
0,H100,-,0,81920
@fleetop:gpu-status 0
@fleetop:process
gpu 0
@fleetop:source amd
@fleetop:gpu-status 1
@fleetop:end
";
    let host = sample(frame);
    assert_eq!(host.vendor_errors, [Vendor::Amd]);
    assert!(
        host.processes.is_none(),
        "missing inventory cannot prove no jobs"
    );
    assert_eq!(host.diagnostics[0].message(), "AMD inventory: query failed");
    assert_eq!(host.gpus[0].occupancy(), Occupancy::Free);
    assert_eq!(host.gpus[0].utilization, None);
    assert_eq!(host.gpus[0].memory.used_mib, Some(0));

    let mut alert = fleetop_core::model::Confirmation::default();
    assert!(!alert.observe(Some(&host)));
    assert!(!alert.observe(Some(&host)));
    let mut next = host;
    next.last_seen = next.last_seen.map(|at| at + time::Duration::SECOND);
    assert!(alert.observe_at(Some(&next), next.last_seen.unwrap()));
}
