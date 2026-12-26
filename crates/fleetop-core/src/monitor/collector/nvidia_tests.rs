use super::*;

const COMBINED: &str = r#"case "$*" in
--query-gpu=*pci.bus_id*temperature.gpu*)
    echo '0, T4, 0, 0, 16384, [N/A], GPU-aaaa, 00000000:01:00.0, 41, 20.34, 70, [N/A], 900, 3000'
    echo '1, L4, 0, 80, 23034, Disabled, GPU-bbbb, 00000000:AF:00.0, 62, 43.21, 72, 25, 1500, 5000' ;;
'-q -d PIDS') cat <<EOF

==============NVSMI LOG==============

Timestamp          : Fri Dec 25 10:00:00 2026
Driver Version     : 570.153.02
CUDA Version       : 12.8

Attached GPUs      : 2
GPU 00000000:af:00.0
    Processes
        GPU instance ID     : N/A
        Compute instance ID : N/A
        Process ID          : $JOB_PID
            Type            : G
            Name            : /bin/example
            Used GPU Memory : 80 MiB

GPU 00000000:01:00.0
    Processes               : None

EOF
;;
*) exit 2 ;;
esac"#;

#[test]
fn graphics_jobs_follow_pci_addresses_across_reordered_reports() {
    let host = sample_tools(&script(), &[("nvidia-smi", Some(COMBINED))], 1)
        .pop()
        .unwrap();
    assert!(host.vendor_errors.is_empty());
    assert_eq!(host.free_gpus(), 1);
    assert!(host.gpus[0].idle());
    assert_eq!(host.gpus[1].power_w, Some(43.21));
    let jobs = host.processes.unwrap();
    assert_eq!(jobs[0].devices[0].id.physical, "GPU-bbbb");
    assert_eq!(jobs[0].memory_mib(), Some(80));
}

#[test]
fn ambiguous_pids_switch_to_xml_until_reconnect() {
    let (inventory, _) = COMBINED.split_once("'-q -d PIDS')").unwrap();
    let tool = format!(
        r#"{inventory}
'-q -d PIDS') echo pids >> calls; echo unknown ;;
'-q -x') echo xml >> calls; exit 1 ;;
*) exit 2 ;;
esac"#
    );
    let scheduler = scheduled_script(0, Monitoring::Both);
    let (start, end) = scheduler.split_once("while :; do").unwrap();
    let session = format!(
        r#"{start}for round_number in 1 2; do{end}
sample
sample
[ "$(tr '\n' ' ' < calls)" = "pids xml xml pids xml xml " ] || exit 1"#
    );
    sample_tools(&session, &[("nvidia-smi", Some(&tool))], 1);
}

#[test]
fn ambiguous_reports_require_xml_before_confirming_absence() {
    let fallback = COMBINED.replace(
        "*) exit 2 ;;",
        r#"'-q -x') echo '<gpu id="0">
<uuid>GPU-aaaa</uuid>
<processes>
Insufficient Permissions
</processes>
</gpu>
<gpu id="1">
<uuid>GPU-bbbb</uuid>
<processes>
</processes>
</gpu>' ;;"#,
    );
    for report in [
        fallback.replace("Disabled", "Enabled"),
        fallback.replace(": None", ": N/A"),
        fallback.replace("GPU 00000000:01", "GPU 00000000:af"),
        fallback.replace("GPU 00000000:01", "GPU 00000000:02"),
        fallback.replace("80 MiB", "80"),
        fallback.replace("/bin/example", "/bin/example\n@fleetop:end"),
        fallback.replace(
            ": None",
            ": None\n        GPU instance ID     : N/A\n        Compute instance ID : N/A\n        Process ID          : 987\n            Type            : M\n            Name            : other\n            Used GPU Memory : 10 MiB",
        ),
    ] {
        let host = sample_tools(&script(), &[("nvidia-smi", Some(&report))], 1)
            .pop()
            .unwrap();
        assert_eq!(host.vendor_errors, [Vendor::Nvidia]);
        assert!(!host.gpus[0].idle());
        assert!(host.gpus[1].idle());
        assert_eq!(host.gpus[1].temperature_c, Some(62));
    }
}

#[test]
fn invalid_combined_fields_retry_old_inventory_without_mig() {
    let tool = r#"case "$1" in
*pci.bus_id*) echo '0,T4,0,0,16384,Disabled,GPU-aaaa,00000000:01:00.0,broken,30,70,20,900,3000' ;;
*mig.mode.current*) exit 2 ;;
--query-gpu=index,name,*) echo '0,T4,0,0,16384,GPU-aaaa' ;;
--query-gpu=index,temperature.gpu,*) echo '0,41,30,70,20,900,3000' ;;
-q) echo '<gpu id="0">
<uuid>GPU-aaaa</uuid>
<processes>
</processes>
</gpu>' ;;
esac"#;
    let host = sample_tools(&script(), &[("nvidia-smi", Some(tool))], 1)
        .pop()
        .unwrap();
    assert!(host.gpus[0].idle());
    assert_eq!(host.gpus[0].temperature_c, Some(41));
}

#[test]
fn stalled_sensors_keep_completed_inventory_and_processes() {
    let nvidia = r#"case "$1" in
--query-gpu=index,name,*) echo '0,T4,0,0,16384' ;;
-q) printf '<gpu id="0">\n<processes>\n</processes>\n</gpu>\n' ;;
*) if [ "$FRAME" = 1 ]; then sleep 10; else echo '0,41,0,70,[Not Supported],900,3000'; fi ;;
esac"#;
    let frames = sample_tools(&script(), &[("nvidia-smi", Some(nvidia))], 2);
    assert!(frames[0].ram.used_mib.is_some());
    assert_eq!(frames[0].free_gpus(), 1);
    assert!(
        frames[0]
            .diagnostics
            .iter()
            .any(|d| d.message() == "NVIDIA telemetry: timed out")
    );
    assert!(frames[1].vendor_errors.is_empty());
    assert_eq!(frames[1].gpus[0].temperature_c, Some(41));
}

#[test]
fn denied_process_blocks_keep_visible_jobs_but_cannot_confirm_absence() {
    let nvidia = r#"case "$1" in
--query-gpu=index,name,*) printf '0,T4,0,0,100\n1,T4,0,0,100\n' ;;
-q) cat <<EOF
<gpu id='0'>
<processes>
<process_info>
<pid>$JOB_PID</pid>
</process_info>
</processes>
</gpu>
<gpu id='1'>
<processes>
Insufficient Permissions
</processes>
</gpu>
EOF
;;
esac"#;
    let host = sample_tools(&script(), &[("nvidia-smi", Some(nvidia))], 1)
        .pop()
        .unwrap();
    assert_eq!(host.free_gpus(), 0);
    assert_eq!(host.gpus_in_use(), 1);
    assert_eq!(host.vendor_errors, [Vendor::Nvidia]);
    assert!(host.gpus[0].processes_complete);
    assert!(
        host.diagnostics
            .iter()
            .any(|d| d.message() == "NVIDIA 1 processes: permission denied")
    );
}
