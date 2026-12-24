use fleetop_core::{model::Occupancy, monitor};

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
    let (tx, rx) = async_channel::unbounded();
    futures_lite::future::block_on(monitor::stream("lab", "lee", &frame[..], tx)).unwrap();
    let host = rx.try_recv().unwrap();
    assert_eq!(host.alias, "lab");
    assert_eq!(host.ssh_user, "lee");
    assert_eq!(host.vendor_errors, [fleetop_core::model::Vendor::Amd]);
    assert_eq!(host.gpus[0].occupancy(), Occupancy::Free);
    assert_eq!(host.gpus[0].utilization, None);
    assert_eq!(host.gpus[0].memory.used_mib, Some(0));
}
