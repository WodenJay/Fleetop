#[cfg(all(test, target_os = "linux"))]
mod amd_tests;
#[cfg(all(test, target_os = "linux"))]
mod ascend_tests;
#[cfg(all(test, target_os = "linux"))]
mod nvidia_tests;
#[cfg(all(test, target_os = "linux"))]
mod tpu_tests;

#[cfg(all(test, target_os = "linux"))]
use crate::model::{Snapshot, Vendor};

pub(super) fn script() -> String {
    assemble("")
}

fn assemble(extra_sources: &str) -> String {
    const SOURCES: &str = concat!(
        "    ",
        include_str!("nvidia.sh"),
        "\n    ",
        include_str!("amd.sh"),
        "\n    ",
        include_str!("ascend.sh"),
        "\n    ",
        include_str!("tpu.sh"),
    );
    let sample = include_str!("sample.sh");
    format!("sources() {{\n{SOURCES}\n{extra_sources}\n}}\n{sample}")
}

#[cfg(all(test, target_os = "linux"))]
fn sample_tools(script: &str, tools: &[(&str, Option<&str>)], count: usize) -> Vec<Snapshot> {
    use super::stream;
    use futures_lite::future;
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
        process::Command,
    };

    let dir = tempfile::tempdir().unwrap();
    for &(name, body) in tools {
        if let Some(body) = body {
            let path = dir.path().join(name);
            fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    // Both shell discovery and Python's shutil.which must see only fixture vendor tools.
    for name in [
        "awk", "cat", "getconf", "grep", "od", "ps", "python3", "sh", "sleep", "timeout", "tr",
        "users",
    ] {
        symlink(format!("/usr/bin/{name}"), dir.path().join(name)).unwrap();
    }
    let output = Command::new("/bin/sh")
        .current_dir(dir.path())
        .env("PATH", dir.path())
        .env("JOB_PID", std::process::id().to_string())
        .args([
            "-c",
            &format!(
                r#"export FRAME=1
sleep() {{ [ "$FRAME" -lt {count} ] || exit 0; FRAME=$((FRAME+1)); }}
{script}"#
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

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn linux_collector_joins_a_real_process_and_host_metrics_in_one_frame() {
        let nvidia = r#"case "$1" in
    --query-gpu=index,name,*) echo '0, T4, 0, 512, 16384, Disabled'
        echo '1, A100, N/A, 0, 40960, Enabled' ;;
    --query-gpu=index,temperature.gpu,*) echo '0, 71, 50, 70, N/A, 900, 3000' ;;
    -q) echo "<gpu id='0000:01:00.0'>
<processes>
<process_info>
<pid>$JOB_PID</pid>
<used_memory>500 MiB</used_memory>
</process_info>
</processes>
</gpu>
<gpu id='0000:02:00.0'>
<processes>
</processes>
</gpu>"
        # A failed query can still return useful jobs, but cannot prove absence.
        if [ "$FRAME" = 2 ]; then exit 1; fi ;;
    *) exit 2 ;;
esac"#;
        let pid = std::process::id();
        let script = assemble(
            r#"
    collect amd <<'AMD'
echo '0, MI250X, 42, -, 64000, -, die-a'
echo '@fleetop:process'
echo "job 0 $JOB_PID -"
AMD
    collect ascend <<'ASCEND'
echo '0:0, 910B, 0, -, -'
if [ "$FRAME" = 1 ]; then sleep 10; fi
echo '@fleetop:process'
echo 'gpu 0:0'
ASCEND
"#,
        );
        let mut frames = sample_tools(&script, &[("nvidia-smi", Some(nvidia))], 2).into_iter();
        let mut host = Snapshot::default();
        host.observe(frames.next().unwrap());
        assert!(host.ram.used_mib.is_some() && host.uptime_secs.is_some());
        assert_eq!(host.gpus[0].temperature_c, Some(71));
        let jobs = host.processes.as_ref().unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].pid, pid);
        assert_eq!(host.vendor_errors, [Vendor::Ascend]);
        assert_eq!(host.gpus.len(), 3);
        assert!(host.gpus[1].idle());
        assert_eq!(host.gpus[2].id.vendor, Vendor::Amd);
        assert_eq!(jobs[0].devices.len(), 2);
        assert_eq!(jobs[0].devices[0].mib, Some(500));
        assert_eq!(jobs[0].memory_mib(), None);
        assert!(jobs[0].user.is_some() && jobs[0].command.is_some());
        host.observe(frames.next().unwrap());
        assert_eq!(host.vendor_errors, [Vendor::Nvidia]);
        assert_eq!(host.gpus_in_use(), 2);
        assert!(!host.gpus[1].idle());
        assert_eq!(host.free_gpus(), 1);
        assert_eq!(host.gpus[3].index, "0:0");
        assert_eq!(host.gpus[2].utilization_history.len(), 2);
    }
}
