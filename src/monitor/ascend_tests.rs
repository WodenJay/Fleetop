use super::*;
use std::{fs, os::unix::fs::PermissionsExt, process::Command};

fn sample(report: &str) -> Snapshot {
    collect(report, 0, "")
}

fn collect(report: &str, status: i32, extra_source: &str) -> Snapshot {
    let tools = tempfile::tempdir().unwrap();
    let smi = tools.path().join("npu-smi");
    fs::write(
        &smi,
        "#!/bin/sh\nprintf '%s\\n' \"$REPORT\"\nexit \"$STATUS\"\n",
    )
    .unwrap();
    fs::set_permissions(smi, fs::Permissions::from_mode(0o755)).unwrap();
    let script = collector().replace("# Additional sources", extra_source);
    let output = Command::new("sh")
        .env("PATH", format!("{}:/usr/bin:/bin", tools.path().display()))
        .env("REPORT", report)
        .env("STATUS", status.to_string())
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

const SINGLE: &str = "| npu-smi 24.1.0 Version: 24.1.0 |
| NPU Name | Health | Power(W) Temp(C) Hugepages-Usage(page) |
| Chip | Bus-Id | AICore(%) Memory-Usage(MB) HBM-Usage(MB) |
+====================+
| 0 910B3 | OK | 101.8 43 0 / 0 |
| 0 | 0000:C1:00.0 | 0 0 / 0 3318 / 65536 |
+--------------------+
| NPU Chip | Process id | Process name | Process memory(MB) | Process id in container |
| No running processes found in NPU 0 |";

const DUO: &str = "| NPU Name | Health | Power(W) Temp(C) Hugepages-Usage(page) |
| Chip Device | Bus-Id | AICore(%) Memory-Usage(MB) |
| 2 310P3 | OK | NA 45 0 / 0 |
| 0 4 | 0000:01:00.0 | 0 1529 / 44280 |
| 2 310P3 | OK | NA 43 0 / 0 |
| 1 5 | 0000:01:00.0 | 0 1412/43693 |
| NPU Chip | Process id | Process name | Process memory(MB) |";

#[test]
fn shared_job_follows_both_chips_on_one_bus_without_inventing_memory() {
    let pid = std::process::id();
    let host = sample(&format!(
        "{DUO}\n| 2 0 | {pid} | | 108 |\n| 2 1 | {pid} | | NA |"
    ));
    let [a, b] = &host.gpus[..] else { panic!() };
    assert_eq!(a.index, "2:0");
    assert_eq!(b.index, "2:1");
    assert_eq!(a.power_w, None);
    assert_eq!(a.memory.used_mib, Some(1529));
    assert_eq!(b.memory.total_mib, Some(43693));
    assert_eq!(host.gpus_in_use(), 2);
    let jobs = host.processes.unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].pid, pid);
    let user = jobs[0].user.as_deref().unwrap();
    assert!(a.used_by(user) && b.used_by(user));
    assert_eq!(jobs[0].devices[0].id, a.id);
    assert_eq!(jobs[0].devices[0].mib, Some(108));
    assert_eq!(jobs[0].devices[1].id, b.id);
    assert_eq!(jobs[0].devices[1].mib, None);
}

const A3: &str = "| NPU Name | Health | Power(W) Temp(C) Hugepages-Usage(page) |
| Chip Phy-ID | Bus-Id | AICore(%) Memory-Usage(MB) HBM-Usage(MB) |
| 96 910C | OK | 162.4 33 0 / 0 |
| 0 8 | 0000:9D:00.0 | NA 0 / 0 70000 / 65536 |
| 96 910C | OK | - 36 0 / 0 |
| 1 9 | 0000:9F:00.0 | 7 0 / 0 2882 / 65536 |
| NPU Chip | Process id | Process name | Process memory(MB) |
| No running processes found in NPU 96 |";

#[test]
fn card_wide_empty_report_applies_to_both_chips_but_card_power_to_neither() {
    let host = sample(A3);
    let [a, b] = &host.gpus[..] else { panic!() };
    assert_eq!(a.power_w, None);
    assert_eq!(b.power_w, None);
    assert_eq!(a.utilization, None);
    assert_eq!(a.memory.used_mib, None);
    assert_eq!(b.temperature_c, Some(36));
    assert_eq!(b.memory.used_mib, Some(2882));
    assert!(a.idle());
    assert!(!b.idle());
    assert!(host.processes.unwrap().is_empty());
}

#[test]
fn incomplete_process_reports_never_confirm_empty_chips() {
    for report in [
        DUO.to_owned(),
        format!("{DUO}\n|No running processes found in NPU 2"),
        format!("{DUO}\n| No running processes found in NPU 2 | Access restricted"),
        format!("{DUO}\n| No running processes found in NPU 2 |\nPermission denied"),
        format!("{DUO}\n| 2 0 | 4294967294 | | 100 |"),
    ] {
        let host = sample(&report);
        assert_eq!(host.gpus.len(), 2);
        assert_eq!(host.free_gpus(), 0);
    }
}

#[test]
fn failed_ascend_inventory_drops_only_its_own_chips_until_recovery() {
    let nvidia = "collect nvidia <<'NVIDIA'\necho '0, T4, 42, 100, 16000'\nNVIDIA";
    let mut host = Snapshot::default();
    for (report, status) in [(SINGLE, 1), ("invalid report", 0)] {
        host.observe(collect(report, status, nvidia));
        assert_eq!(host.vendor_errors, [Vendor::Ascend]);
        assert!(host.uptime_secs.is_some());
        assert_eq!(host.gpus.len(), 1);
        assert_eq!(host.gpus[0].id.vendor, Vendor::Nvidia);
        assert_eq!(host.free_gpus(), 0);
    }
    host.observe(collect(SINGLE, 0, nvidia));
    assert!(host.vendor_errors.is_empty());
    assert_eq!(host.free_gpus(), 1);
    assert_eq!(host.gpus.len(), 2);
    let t4 = host
        .gpus
        .iter()
        .find(|g| g.id.vendor == Vendor::Nvidia)
        .unwrap();
    assert_eq!(t4.utilization_history.len(), 3);
}

#[test]
fn unsupported_compute_and_bandwidth_are_not_ai_core_or_memory_occupancy() {
    let report = SINGLE
        .replace(
            "AICore(%) Memory-Usage(MB) HBM-Usage(MB)",
            "CPU(%) Memory-Bandwidth(%) HBM-Bandwidth(%)",
        )
        .replace("0 0 / 0 3318 / 65536", "42 50 80")
        .replace("Power(W) Temp(C)", "Temp(C)")
        .replace("101.8 43", "43");
    let host = sample(&report);
    let chip = &host.gpus[0];
    assert_eq!(chip.utilization, None);
    assert_eq!(chip.memory.used_mib, None);
    assert_eq!(chip.power_w, None);
    assert_eq!(chip.temperature_c, Some(43));
}

#[test]
fn inventory_excludes_management_chips_and_keeps_full_model_names() {
    let report = DUO.replace("2 310P3", "2 Ascend 310P3").replace(
        "| NPU Chip",
        "| 2 Mcu | OK | - - - |\n| 2 - | - | - - |\n| NPU Chip",
    );
    let host = sample(&report);
    assert_eq!(host.gpus.len(), 2);
    assert_eq!(host.gpus[0].model, "Ascend 310P3");
}

#[test]
fn empty_chip_reports_ai_core_and_hbm_occupancy() {
    let host = sample(SINGLE);
    let [chip] = &host.gpus[..] else { panic!() };
    assert_eq!(chip.id.vendor, Vendor::Ascend);
    assert_eq!(chip.index, "0:0");
    assert_eq!(chip.model, "910B3");
    assert_eq!(chip.utilization, Some(0));
    assert_eq!(chip.memory.used_mib, Some(3318));
    assert_eq!(chip.memory.total_mib, Some(65536));
    assert_eq!(chip.temperature_c, Some(43));
    assert_eq!(chip.power_w, Some(101.8));
    assert!(chip.idle());
}
