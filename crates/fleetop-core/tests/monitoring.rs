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
    assert_eq!(host.alias, "lab");
    assert_eq!(host.ssh_user, "lee");
    assert_eq!(host.vendor_errors, [Vendor::Amd]);
    assert_eq!(host.gpus[0].occupancy(), Occupancy::Free);
    assert_eq!(host.gpus[0].utilization, None);
    assert_eq!(host.gpus[0].memory.used_mib, Some(0));

    let mut alert = fleetop_core::model::Confirmation::default();
    assert!(!alert.observe(Some(&host)));
    assert!(!alert.observe(Some(&host)));
    let mut next = host;
    next.last_seen = next.last_seen.map(|at| at + time::Duration::SECOND);
    assert!(alert.observe(Some(&next)));
}
