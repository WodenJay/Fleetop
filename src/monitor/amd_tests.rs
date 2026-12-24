use super::*;
use std::{fs, os::unix::fs::PermissionsExt, process::Command};

fn samples(amd: &str, nvidia: Option<&str>, count: usize) -> Vec<Snapshot> {
    let tools = tempfile::tempdir().unwrap();
    let install = |name: &str, body: &str| {
        let path = tools.path().join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    };
    install("amd-smi", amd);
    if let Some(body) = nvidia {
        install("nvidia-smi", body);
    }
    let output = Command::new("sh")
        .env("PATH", format!("{}:/usr/bin:/bin", tools.path().display()))
        .env("JOB_PID", std::process::id().to_string())
        .args([
            "-c",
            &format!(
                r#"export FRAME=1
sleep() {{ [ "$FRAME" -lt {count} ] || exit 0; FRAME=$((FRAME+1)); }}
{}"#,
                collector()
            ),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let (tx, rx) = async_channel::unbounded();
    future::block_on(stream("train", "lee", output.stdout.as_slice(), tx)).unwrap();
    (0..count).map(|_| rx.try_recv().unwrap()).collect()
}

#[test]
fn amd_readings_and_visible_jobs_survive_restricted_process_details() {
    let host = samples(r#"case "$1" in
list) echo '[{"gpu":0,"bdf":"0000:23:00.0","partition_id":0}]' ;;
static) echo '{"gpu_data":[{"gpu":0,"asic":{"market_name":"AMD Instinct MI210"}}]}' ;;
metric) echo '{"gpu_data":[{"gpu":0,"usage":{"gfx_activity":{"value":0,"unit":"%"},"umc_activity":{"value":99,"unit":"%"}},"mem_usage":{"total_vram":{"value":65536,"unit":"MB"},"used_vram":{"value":320,"unit":"MB"}},"temperature":{"hotspot":{"value":41,"unit":"C"}},"power":{"socket_power":{"value":139,"unit":"W"}}}]}' ;;
process) echo '[{"gpu":0,"process_list":[{"process_info":{"pid":'"$JOB_PID"',"name":"N/A","memory_usage":{"vram_mem":{"value":1048576,"unit":"B"}}}},{"process_info":{"pid":4194304}},{"process_info":"Permission denied"}]}]' ;;
esac"#, None, 1).pop().unwrap();
    let [gpu] = &host.gpus[..] else { panic!() };
    assert_eq!(gpu.id.vendor, Vendor::Amd);
    assert_eq!(gpu.id.physical, "0000:23:00.0");
    assert_eq!(gpu.model, "AMD Instinct MI210");
    assert_eq!(gpu.utilization, Some(0));
    assert_eq!(gpu.memory.used_mib, Some(320));
    assert_eq!(gpu.memory.total_mib, Some(65536));
    assert_eq!(gpu.temperature_c, Some(41));
    assert_eq!(gpu.power_w, Some(139.));
    assert_eq!(host.vendor_errors, [Vendor::Amd]);
    assert_eq!(host.free_gpus(), 0);
    let jobs = host.processes.unwrap();
    assert_eq!(jobs.len(), 2);
    assert!(gpu.used_by(jobs[0].user.as_deref().unwrap()));
    assert_eq!(jobs[0].memory_mib(), Some(1));
    assert_eq!(jobs[1].memory_mib(), None);
}

#[test]
fn failed_inventory_drops_only_amd_and_recovers_without_claiming_free_capacity() {
    let frames = samples(
        r#"case "$1" in
list) echo '{"gpu":0,"bdf":"0000:23:00.0"}'; [ "$FRAME" != 2 ] ;;
static) echo '{"gpu":0,"asic":{"market_name":"MI100"}}' ;;
metric) echo '{"gpu":0,"usage":{"gfx_activity":0},"mem_usage":{"used_vram":{"value":1,"unit":"GB"}}}' ;;
process) echo '[{"gpu":0,"process_list":[{"process_info":"No running processes detected"}]}]' ;;
esac"#,
        Some(
            r#"case "$1" in
--query-gpu=index,name,*) echo '0, T4, 34, 512, 16384, Disabled, GPU-a' ;;
-q) echo '<gpu id="0">
<processes>
<process_info>
<pid>'"$JOB_PID"'</pid>
</process_info>
</processes>
</gpu>' ;;
esac"#,
        ),
        3,
    );
    let mut host = Snapshot::default();
    for (i, frame) in frames.into_iter().enumerate() {
        host.observe(frame);
        assert!(host.ram.used_mib.is_some());
        assert_eq!(host.free_gpus(), 0);
        assert_eq!(host.gpus[0].id.vendor, Vendor::Nvidia);
        assert_eq!(host.gpus[0].utilization, Some(34));
        let jobs = host.processes.as_ref().unwrap();
        let owner = jobs[0].user.as_deref().unwrap();
        assert!(host.gpus[0].used_by(owner));
        if i == 1 {
            assert_eq!(host.gpus.len(), 1);
            assert_eq!(host.vendor_errors, [Vendor::Amd]);
        } else {
            assert!(host.vendor_errors.is_empty());
            assert_eq!(host.gpus[1].id.vendor, Vendor::Amd);
            assert_eq!(host.gpus[1].index, "0");
            assert_eq!(host.gpus[1].memory.used_mib, None);
            assert!(!host.gpus[1].used_by(owner));
        }
    }
    assert_eq!(host.gpus[0].utilization_history.len(), 3);
    assert_eq!(host.gpus[1].utilization_history[1].value, None);
}

#[test]
fn a_secondary_partition_reports_activity_even_when_the_primary_is_missing() {
    let host = samples(
        r#"case "$1" in
list) echo 'Warning: restricted render group'
      echo '[{"gpu":4,"bdf":"N/A","partition_id":1}]' ;;
static) echo '{"gpu":4,"bus":{"bdf":"0000:42:00.1"},"asic":{"market_name":"Instinct"}}' ;;
metric) echo '{"gpu":4,"usage":{"gfx_activity":16},"mem_usage":{"total_vram":98296}}' ;;
process) echo '{"gpu":4,"process_info":"N/A"}'; exit 1 ;;
esac"#,
        None,
        1,
    )
    .pop()
    .unwrap();
    assert_eq!(host.vendor_errors, [Vendor::Amd]);
    assert_eq!(host.gpus_in_use(), 1);
    let gpu = &host.gpus[0];
    assert_eq!(gpu.utilization, Some(16));
    assert_eq!(gpu.memory.total_mib, None);
}

#[test]
fn older_inventory_without_partition_ids_uses_the_reported_partition_mode() {
    let host = samples(
        r#"case "$1" in
list) echo '[{"gpu":0,"bdf":"0000:0c:00.0"},{"gpu":1,"bdf":"0000:0c:00.1"}]' ;;
static) case "$2" in
    --partition) echo '[{"gpu":0,"partition":{"accelerator_partition":"DPX"}}]' ;;
    *) echo '[{"gpu":0,"asic":{"market_name":"MI300A"}},{"gpu":1,"asic":{"market_name":"MI300A"}}]' ;;
    esac ;;
metric) echo '[{"gpu":0,"usage":{"gfx_activity":0}},{"gpu":1,"usage":{"gfx_activity":60}}]' ;;
process) echo '[{"gpu":0,"process_info":"Not Found"},{"gpu":1,"process_info":"Not Found"}]' ;;
esac"#,
        None, 1,
    ).pop().unwrap();
    assert_eq!(host.gpus.len(), 1);
    assert_eq!(host.gpus[0].model, "MI300A");
    assert_eq!(host.gpus[0].utilization, Some(60));
}

#[test]
fn independent_dies_and_eight_partitions_count_as_three_physical_gpus() {
    let host = samples(r#"case "$1" in
list) echo '[{"gpu":0,"bdf":"0000:10:00.0"},{"gpu":1,"bdf":"0000:11:00.0"},
{"gpu":9,"bdf":"0000:23:00.7","partition_id":7},{"gpu":2,"bdf":"0000:23:00.0","partition_id":0},
{"gpu":3,"bdf":"0000:23:00.1","partition_id":1},{"gpu":4,"bdf":"0000:23:00.2","partition_id":2},
{"gpu":5,"bdf":"0000:23:00.3","partition_id":3},{"gpu":6,"bdf":"0000:23:00.4","partition_id":4},
{"gpu":7,"bdf":"0000:23:00.5","partition_id":5},{"gpu":8,"bdf":"0000:23:00.6","partition_id":6}]' ;;
static) echo '[{"gpu":2,"asic":{"market_name":"MI300X"}},{"gpu":1,"asic":{"market_name":"MI250X"}},{"gpu":0,"asic":{"market_name":"MI250X"}}]' ;;
metric) echo '[{"gpu":1,"usage":{"gfx_activity":12}}, {"gpu":0,"usage":{"gfx_activity":0}},
{"gpu":2,"usage":{"gfx_activity":0},"mem_usage":{"total_vram":196592,"used_vram":283}},
{"gpu":3,"usage":"N/A","mem_usage":{"total_vram":24574,"used_vram":492}}]' ;;
process) echo '[{"gpu":0,"process_info":"Not Found"},{"gpu":1,"process_info":{"pid":'"$JOB_PID"'}},
{"gpu":9,"process_info":{"pid":'"$JOB_PID"'}},{"gpu":3,"process_info":{"pid":'"$JOB_PID"'}}]' ;;
esac"#, None, 1).pop().unwrap();
    assert_eq!(host.gpus.len(), 3);
    assert_eq!(host.gpus[0].utilization, Some(0));
    assert_eq!(host.gpus[1].utilization, Some(12));
    let gpu = &host.gpus[2];
    assert_eq!(gpu.model, "MI300X");
    assert_eq!(gpu.index, "2");
    assert_eq!(gpu.memory.total_mib, Some(196592));
    assert_eq!(gpu.memory.used_mib, Some(283));
    assert_eq!(gpu.utilization, None);
    assert_eq!(host.free_gpus(), 0);
    assert_eq!(host.gpus_in_use(), 2);
    let jobs = host.processes.unwrap();
    assert_eq!(jobs[0].devices.len(), 2);
    assert!(gpu.used_by(jobs[0].user.as_deref().unwrap()));
}
