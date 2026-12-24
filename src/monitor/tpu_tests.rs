use super::*;
use std::{fs, os::unix::fs::PermissionsExt, process::Command};

fn sample(cli: &str, observations: &str) -> Snapshot {
    let tools = tempfile::tempdir().unwrap();
    let tool = tools.path().join("tpu-info");
    fs::write(&tool, format!("#!/bin/sh\n{cli}\n")).unwrap();
    fs::set_permissions(tool, fs::Permissions::from_mode(0o755)).unwrap();
    let script = collector().replace("# TPU observations", observations);
    let output = Command::new("sh")
        .current_dir(tools.path())
        .env("PATH", format!("{}:/usr/bin:/bin", tools.path().display()))
        .env("JOB_PID", std::process::id().to_string())
        .args(["-c", &format!("sleep() {{ exit 0; }}\n{script}")])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    sample_frame(&output.stdout)
}

#[test]
fn rich_tables_keep_duty_and_hbm_separate_from_tensorcore_readings() {
    let host = sample(
        r#"
[ $# = 0 ] || exit 2
cat <<EOF
TPU Chips
┃ Chip        ┃ Type        ┃ Devices ┃ PID      ┃
│ /dev/accel1 │ TPU v4 chip │ 1       │ None     │
│ /dev/accel0 │ TPU v4 chip │ 1       │ $JOB_PID │
TPU Runtime Utilization
┃ Device ┃ HBM Usage (GiB)      ┃ Duty cycle ┃
│ 0      │ 1.50 GiB / 31.25 GiB │ 43.01%     │
│ 1      │ N/A                  │ N/A        │
TensorCore Utilization
┃ Core ID ┃ TensorCore Utilization ┃
│ 0       │ 90.00%                 │
│ 1       │ 23.00%                 │
EOF"#,
        "",
    );
    assert_eq!(host.gpus.len(), 2);
    assert_eq!(host.gpus[0].utilization, None);
    assert_eq!(host.gpus[1].utilization, Some(43));
    assert_eq!(host.gpus[1].memory.used_mib, Some(1536));
    assert_eq!(host.gpus[1].memory.total_mib, Some(32000));
    assert_eq!(host.processes.unwrap()[0].devices[0].index, "/dev/accel0");
}

const IDLE: &str = r#"echo '{"topology":"1xv4","devices":[{"device_id":0,"device_path":"/dev/accel0","process":null,"duty_cycle_pct":null}]}'"#;

const VISIBLE: &str = r#"
proc = Path('proc')
(proc / 'self/ns').mkdir(parents=True)
(proc / 'self/ns/pid').symlink_to('pid:[4026531836]')
(proc / 'self/mountinfo').write_text('24 1 0:22 / /proc rw - proc proc rw\n')
(proc / '1/fd').mkdir(parents=True)
node_id = lambda path: 42
"#;

#[test]
fn missing_runtime_only_qualifies_for_copy_and_alerts_after_a_complete_scan() {
    let host = sample(IDLE, VISIBLE);
    assert!(host.live() && host.gpus[0].idle());
    assert_eq!(host.free_gpus(), 1);
    assert_eq!(host.gpus[0].utilization, None);
    for restriction in [
        "(proc / '42').mkdir()",
        "(proc / 'self/mountinfo').write_text('24 1 0:22 / /proc rw - proc proc rw,hidepid=2')",
        "(proc / '1/fd/4').symlink_to('anon_inode:[vfio-device]')",
        "node_id = lambda path: None",
    ] {
        let host = sample(IDLE, &format!("{VISIBLE}\n{restriction}"));
        assert_eq!(host.gpus.len(), 1);
        assert!(!host.gpus[0].idle());
        assert_eq!(host.free_gpus(), 0);
        assert_eq!(host.gpus_in_use(), 0);
    }
}

#[test]
fn unresolved_runtime_ids_do_not_assign_activity_or_confirm_free_vfio_groups() {
    let host = sample(
        r#"
cat <<EOF
TPU Chips
| Chip | Type | Devices | PID |
| /dev/vfio/23 | TPU v6e chip | 1 | None |
TPU Utilization
| Device | Memory usage | Duty cycle |
| 8 | 17.26 GiB / 31.25 GiB | 100.00% |
EOF"#,
        VISIBLE,
    );
    assert_eq!(host.gpus[0].index, "/dev/vfio/23");
    assert_eq!(host.gpus[0].utilization, None);
    assert_eq!(host.gpus[0].memory.used_mib, None);
    assert_eq!(host.free_gpus(), 0);
}

#[test]
fn multiple_vfio_paths_and_pids_belong_to_one_physical_chip() {
    let host = sample(
        r#"
cat <<EOF
TPU Chips
| Chip | Type | Devices | PID | Path |
| /dev/vfio/3 | TPU7x chip | 2 | 42, 57 | ['/dev/vfio/3', '/dev/vfio/9'] |
EOF"#,
        &format!("{VISIBLE}\n(proc / '1/fd/3').symlink_to('/dev/vfio/9')"),
    );
    assert_eq!(host.gpus.len(), 1);
    assert_eq!(host.gpus_in_use(), 1);
    let jobs = host.processes.unwrap();
    assert_eq!(
        jobs.iter().map(|job| job.pid).collect::<Vec<_>>(),
        [1, 42, 57]
    );
}

#[test]
fn a_partial_scan_still_reports_visible_jobs() {
    let host = sample(
        IDLE,
        &format!("{VISIBLE}\n(proc / '1/fd/3').symlink_to('/dev/accel0')\n(proc / '42').mkdir()"),
    );
    assert_eq!(host.gpus_in_use(), 1);
    assert_eq!(host.processes.unwrap()[0].pid, 1);
}

#[test]
fn an_isolated_failure_keeps_system_metrics() {
    let failed = sample("echo malformed; exit 1", "");
    assert!(failed.live() && failed.uptime_secs.is_some());
    assert_eq!(failed.vendor_errors, [Vendor::Tpu]);
    assert_eq!(failed.free_gpus(), 0);
}

#[test]
fn dashboard_joins_one_job_to_two_of_four_local_v4_chips() {
    let mut host = sample(
        r#"
[ "$*" = 'dashboard --no-streaming --format json' ] || exit 2
cat <<EOF
{"topology":"4xv4","devices":[
 {"device_id":3,"device_path":"/dev/accel3","process":{"pid":$JOB_PID,"name":"python"},"duty_cycle_pct":0},
 {"device_id":1,"device_path":"/dev/accel1","process":null,"duty_cycle_pct":0.2,"memory_used_bytes":1048576,"memory_total_bytes":33554432000},
 {"device_id":0,"device_path":"/dev/accel0","process":{"pid":$JOB_PID},"memory_used_bytes":0},
 {"device_id":2,"device_path":"/dev/accel2","process":null,"hbm_bandwidth_util_pct":45}]}
EOF"#,
        "",
    );
    assert!(host.vendor_errors.is_empty());
    assert_eq!(host.gpus.len(), 4);
    assert!(
        host.gpus
            .iter()
            .all(|g| g.id.vendor == Vendor::Tpu && g.model == "TPU v4")
    );
    let chip = |path: &str| host.gpus.iter().find(|g| g.index == path).unwrap();
    assert_eq!(chip("/dev/accel1").memory.total_mib, Some(32000));
    assert_eq!(chip("/dev/accel1").memory.used_mib, Some(1));
    assert_eq!(chip("/dev/accel2").utilization, None);
    assert_eq!(chip("/dev/accel3").utilization, Some(0));
    assert_eq!(host.gpus_in_use(), 3);
    let job = &host.processes.as_ref().unwrap()[0];
    assert_eq!(job.pid, std::process::id());
    assert_eq!(job.devices.len(), 2);
    assert_eq!(job.memory_mib(), None);
    assert!(job.command.is_some());
    host.ssh_user = job.user.clone().unwrap();
    assert_eq!(host.gpus_used_by_login(), 2);
}
