#[cfg(all(test, target_os = "linux"))]
mod amd_tests;
#[cfg(all(test, target_os = "linux"))]
mod ascend_tests;
mod frame;
mod gpu;
mod process;
mod system;
#[cfg(all(test, target_os = "linux"))]
mod tpu_tests;

use crate::{model::Snapshot, ssh};
use async_channel::Sender;
use async_io::Timer;
use futures_lite::future;
use futures_lite::{AsyncBufReadExt, AsyncRead, StreamExt, io::BufReader};
use std::{io, time::Duration};

pub fn failure_message(error: &io::Error) -> &'static str {
    use io::ErrorKind::*;
    // OpenSSH reports connection failures on stderr, not as distinct exit codes.
    let detail = error.to_string();
    match error.kind() {
        NotFound => "Client not found. Check your OpenSSH installation.",
        InvalidInput => "Check the host and user in your SSH config.",
        InvalidData => "Could not read the server's response.",
        TimedOut => "Timed out waiting for the server.",
        PermissionDenied => "Access denied. Check your permissions.",
        _ if detail.contains("Host key verification failed")
            || detail.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") =>
        {
            "Host key verification failed. Verify the server's identity."
        }
        _ if detail.contains("Permission denied") => {
            "Permission denied. Check your SSH user and key."
        }
        _ if detail.contains("Could not resolve hostname") => {
            "Host not found. Check the hostname and network."
        }
        _ if detail.contains("Connection refused") => "Connection refused. Check the SSH port.",
        _ if detail.contains("Connection timed out") => "Connection timed out.",
        _ if detail.contains("No route to host") || detail.contains("Network is unreachable") => {
            "Server unreachable. Check your network."
        }
        _ if detail.contains("connection closed") || detail.contains("Connection closed") => {
            "Connection closed."
        }
        _ => "Connection failed. Try connecting in a terminal.",
    }
}

fn collector() -> String {
    include_str!("sample.sh")
        .replace("# amd source", include_str!("amd.sh"))
        .replace("# ascend source", include_str!("ascend.sh"))
        .replace("# tpu source", include_str!("tpu.sh"))
}

pub async fn run(alias: String, updates: Sender<Snapshot>) -> io::Result<()> {
    if let Some(root) = crate::UI_SMOKE.get() {
        let sample = std::fs::read(root.join(format!("{alias}.sample")))?;
        stream(&alias, "lee", sample.as_slice(), updates.clone()).await?;
        // Keep the fixture connected until the UI drops its receiver.
        updates.closed().await;
        return Ok(());
    }
    ssh::run(&alias, &collector(), async |user, output| {
        stream(&alias, &user, output, updates).await
    })
    .await
}

async fn stream(
    alias: &str,
    user: &str,
    output: impl AsyncRead + Unpin,
    updates: Sender<Snapshot>,
) -> io::Result<()> {
    read_frames(alias, user, output, updates, Duration::from_secs(15)).await
}

async fn read_frames(
    alias: &str,
    user: &str,
    output: impl AsyncRead + Unpin,
    updates: Sender<Snapshot>,
    timeout: Duration,
) -> io::Result<()> {
    let mut deadline = Timer::after(timeout);
    let mut lines = BufReader::new(output).lines();
    let mut decoder = frame::Decoder::new(alias, user);
    // Only a complete sample proves the remote collector is still advancing.
    while let Some(line) = future::or(
        async {
            (&mut deadline).await;
            Some(Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "timed out waiting for a complete sample",
            )))
        },
        lines.next(),
    )
    .await
    {
        if let Some(snapshot) = decoder.read(&line?) {
            if updates.send(snapshot).await.is_err() {
                break;
            }
            deadline.set_after(timeout);
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn sample_frame(output: &[u8]) -> Snapshot {
    let (tx, rx) = async_channel::unbounded();
    futures_lite::future::block_on(stream("train", "lee", output, tx)).unwrap();
    rx.try_recv().unwrap()
}

#[cfg(all(test, target_os = "linux"))]
fn sample_tools(script: &str, tools: &[(&str, Option<&str>)], count: usize) -> Vec<Snapshot> {
    use std::{fs, os::unix::fs::PermissionsExt, process::Command};

    let dir = tempfile::tempdir().unwrap();
    for &(name, body) in tools {
        if let Some(body) = body {
            let path = dir.path().join(name);
            fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    let output = Command::new("sh")
        .current_dir(dir.path())
        .env("PATH", format!("{}:/usr/bin:/bin", dir.path().display()))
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

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    use crate::model::Vendor;
    use futures_lite::future::block_on;

    #[cfg(target_os = "linux")]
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
        let script = collector().replace(
            "    # Additional sources",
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

    #[cfg(target_os = "linux")]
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
        let host = sample_tools(&collector(), &[("nvidia-smi", Some(nvidia))], 1)
            .pop()
            .unwrap();
        assert_eq!(host.free_gpus(), 0);
        assert_eq!(host.gpus_in_use(), 1);
        assert_eq!(host.vendor_errors, [Vendor::Nvidia]);
    }

    #[test]
    fn incomplete_frame_expires_even_with_an_open_transport() {
        use futures_lite::AsyncReadExt;
        let partial = b"@fleetop:gpu\n0, T4, 10, 500, 16384\n";
        let output = (&partial[..]).chain(futures_lite::io::repeat(b'\n'));
        let (tx, rx) = async_channel::bounded(1);
        let err = block_on(read_frames(
            "lab",
            "lee",
            output,
            tx,
            Duration::from_millis(10),
        ))
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert_eq!(failure_message(&err), "Timed out waiting for the server.");
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn connection_errors_keep_useful_ssh_reasons_without_raw_output() {
        for (diagnostic, message) in [
            (
                "lee@lab: Permission denied (publickey).",
                "Permission denied. Check your SSH user and key.",
            ),
            (
                "Host key verification failed.",
                "Host key verification failed. Verify the server's identity.",
            ),
            (
                "proxy: unexpected output at line 87",
                "Connection failed. Try connecting in a terminal.",
            ),
        ] {
            assert_eq!(failure_message(&io::Error::other(diagnostic)), message);
        }
    }
}
