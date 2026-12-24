use super::*;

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
