use super::*;

fn sample(cli: &str, observations: &str) -> Snapshot {
    let script = format!("printf '0020\\t1ae0005e\\t0\\n' > pci\n{}", script())
        .replace("/proc/bus/pci/devices", "pci")
        .replace("/sys/bus/pci/devices/*/device", "missing")
        .replace("# TPU observations", observations);
    sample_tools(
        &script,
        &[("tpu-info", (!cli.is_empty()).then_some(cli))],
        1,
    )
    .pop()
    .unwrap()
}

const PCI: &str = r#"
sysfs = Path('sys')
def function(addr, device, sub='0000', vendor='1ae0'):
    pci = sysfs / 'bus/pci/devices' / ('0000:00:' + addr)
    pci.mkdir(parents=True)
    for name, value in [('vendor', vendor), ('device', device), ('subsystem_vendor', '1ae0'), ('subsystem_device', sub)]:
        (pci / name).write_text('0x' + value + '\n')
    return pci
function('01.0', '0042')
function('02.0', '005e', vendor='1234')
function('03.0', '006f', '00af')
"#;

#[test]
fn native_inventory_counts_slots_and_never_guesses_jobs_or_metrics() {
    let host = sample(
        "",
        &format!(
            "{PCI}\nfunction('04.1', '0076', '00f2')\nfunction('04.0', '0076', '00f2')\nfunction('05.0', '0027', '004e')"
        ),
    );
    assert!(host.vendor_errors.is_empty());
    assert_eq!(host.gpus.len(), 2);
    assert_eq!(host.gpus[0].id.physical, "0000:00:04");
    assert_eq!(host.gpus[0].model, "TPU7x");
    assert_eq!(host.gpus[1].model, "TPU v2");
    assert!(
        host.gpus
            .iter()
            .all(|g| g.utilization.is_none() && g.memory.total_mib.is_none())
    );
    assert_eq!(host.free_gpus(), 0);
    assert_eq!(host.gpus_in_use(), 0);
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

const PROC: &str = r#"
proc = Path('proc')
(proc / 'self/ns').mkdir(parents=True)
(proc / 'self/ns/pid').symlink_to('pid:[4026531836]')
(proc / 'self/mountinfo').write_text('24 1 0:22 / /proc rw - proc proc rw\n')
(proc / '1/fd').mkdir(parents=True)
"#;

const DEV: &str = r#"
from types import SimpleNamespace
devices = {}
backing_nodes = {name: os.makedev(1, i) for i, name in enumerate(['/dev/null', '/dev/zero', '/dev/full', '/dev/random', '/dev/urandom'])}
real_stat = os.stat
def device_stat(path, *args, **kwargs):
    if kwargs.get('follow_symlinks', True) and isinstance(path, Path) and path.parent.name == 'fd':
        path = os.readlink(path)
        if path not in devices:
            raise FileNotFoundError(path)
    if isinstance(path, str) and path.startswith('/dev/'):
        return SimpleNamespace(st_mode=stat.S_IFCHR, st_rdev=backing_nodes[devices.get(path, path)])
    return real_stat(path, *args, **kwargs)
os.stat = device_stat
def node(name, path, backing):
    path.mkdir(parents=True)
    devices[name] = backing
    dev = os.stat(backing).st_rdev
    (path / 'dev').write_text(f'{os.major(dev)}:{os.minor(dev)}')

"#;

const NODES: &str = r#"
def gasket(slot, index, backing):
    pci = function(slot, '005e')
    entry = pci / 'accel' / ('accel' + index)
    node('/dev/accel' + index, entry, backing)
    link = sysfs / 'class/accel' / entry.name
    link.parent.mkdir(parents=True, exist_ok=True)
    link.symlink_to(entry.resolve(), target_is_directory=True)

gasket('04.0', '8', '/dev/null')
gasket('05.0', '3', '/dev/zero')
gasket('06.0', '4', '/dev/full')
gasket('07.0', '0', '/dev/random')
job = proc / os.environ['JOB_PID'] / 'fd'
job.mkdir(parents=True)
(job / '12').symlink_to('/dev/accel8')
(job / '13').symlink_to('/dev/accel3')
"#;

#[test]
fn native_gasket_joins_jobs_by_pci_ancestor_and_requires_complete_visibility() {
    let fixture = format!("{PCI}{PROC}{DEV}{NODES}");
    let host = sample("", &fixture);
    assert_eq!(host.gpus.len(), 4);
    assert_eq!(host.gpus[0].index, "/dev/accel8");
    assert_eq!(host.gpus[0].id.physical, "0000:00:04");
    assert_eq!(host.gpus_in_use(), 2);
    assert_eq!(host.free_gpus(), 2);
    let jobs = host.processes.unwrap();
    assert_eq!(jobs[0].devices.len(), 2);
    assert!(jobs[0].user.is_some() && jobs[0].command.is_some());
    assert_eq!(jobs[0].memory_mib(), None);
    for restriction in [
        "(proc / '42').mkdir()",
        "(job / '14').symlink_to('/missing-device')",
    ] {
        let restricted = sample("", &format!("{fixture}\n{restriction}"));
        assert_eq!(restricted.gpus_in_use(), 2);
        assert_eq!(restricted.free_gpus(), 0);
    }
    let mismatched = sample(
        "",
        &format!("{fixture}\ndevices['/dev/accel4'] = '/dev/zero'"),
    );
    assert_eq!(mismatched.free_gpus(), 1);
}

const VFIO: &str = r#"
driver = sysfs / 'bus/pci/drivers/vfio-pci'
driver.mkdir(parents=True)
def vfio(slot, number, backing):
    pci = function(slot, '0076', '00f2')
    (pci / 'driver').symlink_to(driver.resolve(), target_is_directory=True)
    group = sysfs / 'kernel/iommu_groups' / number
    (group / 'devices').mkdir(parents=True)
    (pci / 'iommu_group').symlink_to(group.resolve(), target_is_directory=True)
    (group / 'devices' / pci.name).symlink_to(pci.resolve(), target_is_directory=True)
    node('/dev/vfio/' + number, sysfs / 'class/vfio' / number, backing)
    return pci
first = vfio('04.0', '21', '/dev/null')
second = vfio('04.1', '37', '/dev/zero')
other = vfio('08.0', '5', '/dev/full')
node('/dev/vfio/devices/vfio9', first / 'vfio-dev/vfio9', '/dev/random')
fd = proc / '1/fd'
(fd / '3').symlink_to('/dev/vfio/37')
(fd / '4').symlink_to('/dev/vfio/devices/vfio9')
devices['/dev/vfio/4'] = devices['/dev/vfio/vfio'] = '/dev/urandom'
(fd / '5').symlink_to('/dev/vfio/4')
(fd / '6').symlink_to('/dev/vfio/vfio')
"#;

#[test]
fn vfio_requires_the_bound_function_and_unambiguous_group_membership() {
    let fixture = format!("{PCI}{PROC}{DEV}{VFIO}");
    let host = sample("", &fixture);
    assert_eq!(host.gpus.len(), 2);
    assert_eq!(host.gpus[0].id.physical, "0000:00:04");
    assert_eq!(host.gpus[0].index, "/dev/vfio/21");
    assert_eq!(host.free_gpus(), 1);
    assert_eq!(host.processes.unwrap()[0].devices.len(), 1);
    for restriction in [
        "(second / 'driver').unlink()",
        "(second / 'iommu_group/devices/foreign').symlink_to(other.resolve())",
        "devices['/dev/vfio/37'] = '/dev/urandom'",
    ] {
        let host = sample(
            "",
            &format!("{fixture}\n(fd / '4').unlink()\n{restriction}"),
        );
        assert_eq!(host.gpus_in_use(), 0);
        assert_eq!(host.free_gpus(), 1);
    }
    let cdev = sample("", &format!("{fixture}\n(fd / '3').unlink()"));
    assert_eq!(cdev.gpus_in_use(), 1);
}

#[test]
fn anonymous_vfio_handles_need_a_device_syspath_to_confirm_occupancy() {
    let fixture =
        format!("{PCI}{PROC}{DEV}{VFIO}\n(fd / '9').symlink_to('anon_inode:[vfio-device]')");
    let unknown = sample("", &fixture);
    assert_eq!(unknown.gpus_in_use(), 1);
    assert_eq!(unknown.free_gpus(), 0);
    let resolved = sample(
        "",
        &format!(
            "{fixture}\n(proc / '1/fdinfo').mkdir()\n(proc / '1/fdinfo/9').write_text('vfio-device-syspath: ' + str(other.resolve()))"
        ),
    );
    assert_eq!(resolved.gpus_in_use(), 2);
}

#[test]
fn unrelated_pci_devices_are_quiet_and_tpu_info_remains_authoritative() {
    let empty = sample("", &format!("{PCI}\nproc = None"));
    assert!(empty.live() && empty.gpus.is_empty() && empty.vendor_errors.is_empty());
    let fixture = format!("{PCI}{PROC}{DEV}{NODES}");
    let preferred = sample(IDLE, &fixture);
    assert_eq!(preferred.gpus.len(), 1);
    assert_eq!(preferred.gpus[0].index, "/dev/accel0");
    assert_eq!(preferred.gpus[0].id.physical, "0000:00:07");
    let failed = sample("exit 1", &fixture);
    assert!(failed.gpus.is_empty());
    assert_eq!(failed.vendor_errors, [Vendor::Tpu]);
}

fn visible() -> String {
    format!("{PCI}{PROC}{DEV}{NODES}")
}

#[test]
fn missing_runtime_only_qualifies_for_copy_and_alerts_after_a_complete_scan() {
    let host = sample(IDLE, &visible());
    assert!(host.live() && host.gpus[0].idle());
    assert_eq!(host.free_gpus(), 1);
    assert_eq!(host.gpus[0].utilization, None);
    for restriction in [
        "(proc / '42').mkdir()",
        "(proc / 'self/mountinfo').write_text('24 1 0:22 / /proc rw - proc proc rw,hidepid=2')",
        "(proc / '1/fd/4').symlink_to('anon_inode:[vfio-device]')",
        "devices['/dev/accel0'] = '/dev/full'",
    ] {
        let host = sample(IDLE, &format!("{}\n{restriction}", visible()));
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
        &visible(),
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
| /dev/vfio/21 | TPU7x chip | 2 | 42, 57 | ['/dev/vfio/21', '/dev/vfio/37'] |
EOF"#,
        &format!("{PCI}{PROC}{DEV}{VFIO}"),
    );
    assert_eq!(host.gpus.len(), 1);
    assert_eq!(host.gpus_in_use(), 1);
    let jobs = host.processes.unwrap();
    assert_eq!(
        jobs.iter().map(|job| job.pid).collect::<Vec<_>>(),
        [1, 42, 57]
    );
    assert!(
        jobs.iter()
            .all(|job| job.user.is_none() && job.command.is_none())
    );
}

#[test]
fn rich_table_requires_all_advertised_paths_before_confirming_idle() {
    let fixture = format!("{PCI}{PROC}{DEV}{VFIO}\n(fd / '3').unlink()\n(fd / '4').unlink()");
    let tool = r#"cat <<EOF
| Chip | Type | Devices | PID | Path |
| /dev/vfio/21 | TPU7x chip | 2 | None | ['/dev/vfio/21', '/dev/vfio/37'] |
EOF"#;
    assert_eq!(sample(tool, &fixture).free_gpus(), 1);
    for alias in ["21", "5", "404"] {
        let incomplete = sample(&tool.replace("vfio/37", &format!("vfio/{alias}")), &fixture);
        assert_eq!(incomplete.gpus.len(), 1);
        assert_eq!(incomplete.free_gpus(), 0);
    }
}

#[test]
fn dashboard_groups_cores_by_slot_without_summing_memory_or_losing_activity() {
    let fixture = format!("{PCI}{PROC}{DEV}{NODES}")
        .replace("function(slot, '005e')", "function(slot, '0027', '004f')")
        .replace("gasket('05.0'", "gasket('04.1'");
    let tool = r#"cat <<EOF
{"topology":"1xv3","devices":[
 {"device_path":"/dev/accel8","memory_used_bytes":1048576,"duty_cycle_pct":24},
 {"device_path":"/dev/accel3","memory_used_bytes":1048576,"duty_cycle_pct":0}]}
EOF"#;
    let host = sample(tool, &fixture);
    assert_eq!(host.gpus.len(), 1);
    assert_eq!(host.gpus[0].id.physical, "0000:00:04");
    assert_eq!(host.gpus[0].utilization, Some(24));
    assert_eq!(host.gpus[0].memory.used_mib, None);
    assert_eq!(host.processes.unwrap()[0].devices.len(), 1);
}

#[test]
fn guessed_dashboard_groups_cannot_override_verified_vfio_identity() {
    let tool = r#"echo '{"topology":"2x7x","devices":[{"device_path":"/dev/vfio/4","duty_cycle_pct":90,"process":{"pid":42}},{"device_path":"/dev/vfio/5"}]}'"#;
    let host = sample(tool, &format!("{PCI}{PROC}{DEV}{VFIO}"));
    assert_eq!(host.gpus.len(), 2);
    assert!(host.gpus.iter().all(|g| g.utilization.is_none()));
    assert!(host.gpus.iter().any(|g| g.id.physical == "0000:00:04"));
    assert_eq!(host.free_gpus(), 0);
    let jobs = host.processes.unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].pid, 1);
}

#[test]
fn a_partial_scan_still_reports_visible_jobs() {
    let host = sample(
        IDLE,
        &format!(
            "{}\n(proc / '1/fd/3').symlink_to('/dev/accel0')\n(proc / '42').mkdir()",
            visible()
        ),
    );
    assert_eq!(host.gpus_in_use(), 1);
    assert!(!host.gpus[0].processes_complete);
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
    assert_eq!(job.pid, JOB_PID);
    assert_eq!(job.devices.len(), 2);
    assert_eq!(job.memory_mib(), None);
    assert!(job.command.is_some());
    host.ssh_user = job.user.clone().unwrap();
    assert_eq!(host.gpus_used_by_login(), 2);
}
