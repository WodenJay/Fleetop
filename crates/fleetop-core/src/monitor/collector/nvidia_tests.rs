use super::*;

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
}
