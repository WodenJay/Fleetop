#[cfg(all(test, target_os = "linux"))]
mod amd_tests;
#[cfg(all(test, target_os = "linux"))]
mod ascend_tests;
mod gpu;
mod process;
mod system;
#[cfg(all(test, target_os = "linux"))]
mod tpu_tests;

use crate::{
    model::{Snapshot, Vendor},
    ssh,
};
use async_channel::Sender;
use async_io::Timer;
use futures_lite::future;
use futures_lite::{AsyncBufReadExt, AsyncRead, StreamExt, io::BufReader};
use std::{io, time::Duration};

#[derive(PartialEq)]
enum Section {
    Gpu,
    Process,
    Conditions,
    System,
    Ignore,
}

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
    let mut frame = None;
    let mut processes = process::Rows::default();
    let mut system = system::System::default();
    let mut previous = None;
    let mut section = Section::Ignore;
    let mut inventory = gpu::Inventory::default();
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
        let line = line?;
        match line.as_str() {
            marker if let Some(source) = marker.strip_prefix("@fleetop:source ") => {
                inventory = gpu::Inventory::default();
                inventory.vendor = match source {
                    "nvidia" => Vendor::Nvidia,
                    "amd" => Vendor::Amd,
                    "ascend" => Vendor::Ascend,
                    "tpu" => Vendor::Tpu,
                    _ => {
                        section = Section::Ignore;
                        continue;
                    }
                };
                section = Section::Gpu;
            }
            "@fleetop:gpu" => {
                inventory = gpu::Inventory::default();
                section = Section::Gpu;
                processes = process::Rows::default();
                system = system::System::default();
                frame = Some(Snapshot {
                    alias: alias.into(),
                    ssh_user: user.into(),
                    ..Default::default()
                })
            }
            marker if let Some(status) = marker.strip_prefix("@fleetop:gpu-status ") => {
                if let Some(host) = &mut frame {
                    inventory.finish(host, status);
                }
                section = Section::Ignore;
            }
            "@fleetop:end" => {
                section = Section::Ignore;
                if let Some(mut snapshot) = frame.take() {
                    processes.apply(&mut snapshot);
                    system.finish(&mut snapshot, &mut previous);
                    snapshot.last_seen = Some(time::OffsetDateTime::now_utc());
                    if updates.send(snapshot).await.is_err() {
                        break;
                    }
                    deadline.set_after(timeout);
                }
            }
            "@fleetop:process" => section = Section::Process,
            "@fleetop:conditions" => section = Section::Conditions,
            "@fleetop:system" => section = Section::System,
            marker if marker.starts_with("@fleetop:") => section = Section::Ignore,
            _ if section == Section::Process => {
                if let Some(host) = &frame {
                    processes.read(&host.gpus, inventory.vendor, &line);
                }
            }
            _ if section == Section::Conditions => {
                if let Some(host) = &mut frame {
                    if line == "query-failed" {
                        if !host.vendor_errors.contains(&inventory.vendor) {
                            host.vendor_errors.push(inventory.vendor);
                        }
                    } else {
                        gpu::conditions(&mut host.gpus, inventory.vendor, &line);
                    }
                }
            }
            _ if section == Section::System => {
                if let Some(host) = &mut frame {
                    system.read(host, &line);
                }
            }
            _ if section == Section::Gpu => inventory.read(&line),
            _ => {}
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
    fn failed_hardware_query_does_not_discard_valid_process_coverage() {
        let host = sample_frame(
            b"@fleetop:gpu
0,T4,0,0,100
@fleetop:gpu-status 0
@fleetop:process
gpu 0
@fleetop:conditions
query-failed
@fleetop:end\n",
        );
        assert_eq!(host.free_gpus(), 1);
        assert_eq!(host.vendor_errors, [Vendor::Nvidia]);
    }

    #[test]
    fn fractional_activity_prevents_free_even_with_a_complete_empty_report() {
        let host = sample_frame(
            b"@fleetop:gpu
@fleetop:source ascend
0:0,910B,0.5,0,100
0:1,910B,0.0,0,100
0:2,910B,100.1,0,100
@fleetop:gpu-status 0
@fleetop:process
gpu 0:0
gpu 0:1
@fleetop:end\n",
        );
        assert_eq!(host.gpus_in_use(), 1);
        assert_eq!(host.free_gpus(), 1);
        assert_eq!(host.gpus[0].utilization, Some(1));
        assert_eq!(host.gpus[1].utilization, Some(0));
        assert_eq!(host.gpus[2].utilization, None);
    }

    #[test]
    fn malformed_processes_cannot_confirm_free_capacity() {
        let host = sample_frame(
            b"@fleetop:gpu
0, T4, 0, 0, 16000
@fleetop:gpu-status 0
@fleetop:process
gpu 0
@fleetop:source ascend
0:0, 910B, -, -, -
0:1, 910B, 0, -, -
@fleetop:gpu-status 0
@fleetop:process
job 0:0 42 -
job 0:1 invalid -
gpu 0:1
ps 42 lee 1 5
@fleetop:end\n",
        );
        assert_eq!(host.free_gpus(), 1);
        assert!(host.gpus[0].idle());
        assert!(host.gpus[1].used_by("lee"));
        assert!(!host.gpus[2].idle());
        assert_eq!(host.vendor_errors, [Vendor::Ascend]);
    }

    #[test]
    fn nvidia_uuid_links_mig_jobs_even_when_enumeration_changes() {
        let host = sample_frame(
            b"@fleetop:gpu
0, A100, -, 80, 40000, Enabled, GPU-a
1, T4, 0, 0, 16000, GPU-b
@fleetop:gpu-status 0
@fleetop:process
job GPU-a 42 30
job GPU-a 42 50
gpu GPU-a
gpu GPU-b
ps 42 lee 1 30
@fleetop:end\n",
        );
        assert_eq!(host.gpus[1].id.physical, "GPU-b");
        assert!(host.gpus[1].idle());
        assert!(host.gpus[0].used_by("lee"));
        let jobs = host.processes.unwrap();
        assert_eq!(jobs[0].devices.len(), 1);
        assert_eq!(jobs[0].memory_mib(), Some(80));
    }

    #[test]
    fn a_failed_source_breaks_only_its_own_chart_and_recovers_after_renumbering() {
        let mut host = Snapshot::default();
        for (sample, status) in [
            ("0, A, 80, 40, 100, -, x\n1, B, 55, 20, 100, -, y", 0),
            ("0, A, 0, 0, 100, -, x", 137),
            ("0, A, 0, 0, 100, -, x\nmalformed", 0),
            ("0, B, 60, 20, 100, -, y\n1, A, 40, 20, 100, -, x", 0),
        ] {
            host.observe(sample_frame(
                format!(
                    "@fleetop:gpu
0, T4, 25, 40, 100
@fleetop:gpu-status 0
@fleetop:source amd
{sample}
@fleetop:gpu-status {status}
@fleetop:process
gpu 0
@fleetop:system
cores 8
@fleetop:end\n"
                )
                .as_bytes(),
            ));
            assert!(host.live());
            assert_eq!(host.cores, Some(8));
            assert_eq!(host.free_gpus(), 0);
            if status != 0 || sample.contains("malformed") {
                assert_eq!(host.gpus.len(), 1);
                assert_eq!(host.gpus[0].model, "T4");
                assert_eq!(host.vendor_errors, [Vendor::Amd]);
            }
        }
        assert!(host.vendor_errors.is_empty());
        assert_eq!(host.gpus[0].utilization_history.len(), 4);
        assert_eq!(host.gpus[1].utilization_history[0].value, Some(55.));
        assert_eq!(
            host.gpus[2]
                .utilization_history
                .iter()
                .map(|s| s.value)
                .collect::<Vec<_>>(),
            [Some(80.), None, None, Some(40.)]
        );
    }

    #[test]
    fn mixed_devices_keep_jobs_and_memory_on_their_physical_chip() {
        let host = sample_frame(
            b"@fleetop:gpu
0, T4, 0, 40, 16000
@fleetop:gpu-status 0
@fleetop:process
job 0 42 40
gpu 0
@fleetop:source amd
0, MI250X, 80, 300, 64000, -, die-a
1, MI250X, -, -, -, -, die-b
@fleetop:gpu-status 0
@fleetop:process
job 0 42 -
job 0 57 300
job 0 57 300
gpu 0
gpu 1
ps 42 lee 1 30
ps 57 sam 2 20
@fleetop:conditions
0, 52, 198.5
@fleetop:system
cores 8
@fleetop:end\n",
        );
        assert_eq!(host.gpus.len(), 3);
        assert_eq!(host.cores, Some(8));
        assert_eq!(host.gpus_used_by_login(), 2);
        assert_eq!(host.gpus[0].temperature_c, None);
        assert_eq!(host.gpus[1].temperature_c, Some(52));
        assert!(!host.gpus[0].used_by("sam"));
        assert!(host.gpus[1].used_by("sam"));
        assert_eq!(host.gpus[2].memory.used_mib, None);
        assert_eq!(host.gpus[2].utilization, None);
        let jobs = host.processes.unwrap();
        assert_eq!(jobs[0].devices.len(), 2);
        assert_eq!(jobs[0].memory_mib(), None);
        assert_eq!(jobs[1].memory_mib(), Some(300));
    }

    #[test]
    fn shared_gpus_join_linux_metadata_once_per_gpu_pid() {
        let output = b"@fleetop:gpu
0, NVIDIA T4, 0, 500, 16384, Disabled
1, NVIDIA T4, 0, 200, 16384, Disabled
@fleetop:gpu-status 0
@fleetop:process
job 0 42 300
job 0 57 200
gpu 0
job 1 42 200
gpu 1
ps 42 lee 129.4 900
ps 57 sam 0.1 300
ps 99 lee 1.0 10
args 42 987 707974686f6e00747261696e2e707900
@fleetop:conditions
1, 62, 43.21, 70.00, 25, 1500, 5000
@fleetop:system
cores 8
@fleetop:end
";
        let host = sample_frame(output);
        assert_eq!(host.gpus_used_by_login(), 2);
        assert!(host.gpus[0].used_by("sam"));
        assert_eq!(host.gpus[1].temperature_c, Some(62));
        assert_eq!(host.cores, Some(8));
        let jobs = host.processes.unwrap();
        assert_eq!(jobs.len(), 2);
        let job = jobs.iter().find(|p| p.pid == 42).unwrap();
        assert_eq!(job.user.as_deref(), Some("lee"));
        assert_eq!(job.command.as_deref(), Some("python train.py"));
        assert_eq!(job.start_ticks, Some(987));
        assert_eq!(job.cpu_percent, Some(129.4));
        assert_eq!(job.runtime_secs, Some(900));
        assert_eq!(job.memory_mib(), Some(500));
        assert_eq!(job.devices[0].mib, Some(300));
        assert_eq!(job.devices[1].index, "1");
    }

    #[test]
    fn incomplete_visibility_preserves_readings_and_never_invents_idle() {
        let output = b"@fleetop:gpu
0, NVIDIA T4, 0, 500, 16384, Disabled
1, NVIDIA T4, 0, 200, 16384, Disabled
2, NVIDIA T4, N/A, 100, 16384, Disabled
3, NVIDIA T4, N/A, 0, 16384, Disabled
4, NVIDIA T4, N/A, 0, 16384, Disabled
5, NVIDIA T4, 1, 0, 16384, Disabled
@fleetop:gpu-status 0
@fleetop:process
job 0 42 300
job 0 57 100
gpu 0
job 1 42 -
gpu 1
job 2 57 -
gpu 2
gpu 3
gpu 5
ps 42 lee 0.0 230
args 42 19 610a40666c6565746f703a656e640aff00
@fleetop:end
@fleetop:gpu
0, NVIDIA T4, 0, 500, 16384, Disabled
@fleetop:gpu-status 0
@fleetop:process
@fleetop:end
";
        let (tx, rx) = async_channel::bounded(2);
        block_on(stream("eval", "lee", &output[..], tx)).unwrap();
        let host = rx.try_recv().unwrap();
        assert_eq!(host.gpus_used_by_login(), 2);
        assert_eq!(host.gpus[0].memory.used_mib, Some(500));
        assert_eq!(
            host.gpus[0].memory_by_user().collect::<Vec<_>>(),
            [(Some("lee"), 300), (None, 200)]
        );
        assert_eq!(
            host.gpus[1].memory_by_user().collect::<Vec<_>>(),
            [(None, 200)]
        );
        assert_eq!(host.gpus_in_use(), 4);
        assert_eq!(host.free_gpus(), 1);
        assert_eq!(host.gpus[3].utilization, None);
        assert!(!host.gpus[2].idle());
        assert!(host.gpus[3].idle());
        assert!(!host.gpus[4].idle());
        let jobs = host.processes.unwrap();
        assert_eq!(jobs[0].memory_mib(), None);
        assert_eq!(jobs[0].command.as_deref(), Some("a @fleetop:end �"));
        assert_eq!(jobs[1].user, None);
        let next = rx.try_recv().unwrap();
        assert!(next.processes.is_none());
        assert_eq!(next.gpus_in_use(), 0);
        assert!(!next.gpus[0].idle());
        assert_eq!(
            next.gpus[0].memory_by_user().collect::<Vec<_>>(),
            [(None, 500)]
        );
    }

    #[test]
    fn linux_metrics_use_interval_cpu_and_observed_sessions_even_without_gpus() {
        let output = b"@fleetop:gpu
@fleetop:system
cpu 10 0 10 80 5 0 0 0 2 0
@fleetop:end
@fleetop:gpu
@fleetop:system
cpu 30 0 15 150 10 0 0 0 12 0
cores 8
load 1.45 2.1 3.0
uptime 5623.45 6622.3
MemTotal: 8192 kB
MemAvailable: 3072 kB
users lee sam sam
@fleetop:end
";
        let (tx, rx) = async_channel::bounded(2);
        block_on(stream("eval", "alex", &output[..], tx)).unwrap();
        let first = rx.try_recv().unwrap();
        assert_eq!(first.cpu_percent, None);
        assert_eq!(first.logged_in, None);
        let host = rx.try_recv().unwrap();
        assert_eq!(host.cpu_percent, Some(25));
        assert_eq!(host.cores, Some(8));
        assert_eq!(host.load, Some(1.45));
        assert_eq!(host.uptime_secs, Some(5623));
        assert_eq!(host.ram.total_mib, Some(8));
        assert_eq!(host.ram.used_mib, Some(5));
        assert_eq!(host.logged_in.unwrap(), ["lee", "sam", "sam"]);
    }

    #[test]
    fn conditions_follow_physical_indices_and_preserve_missing_values() {
        let output = b"@fleetop:gpu
2, A100, 25, 1000, 40000, Enabled
0, T4, 30, 2048, 16000
@fleetop:gpu-status 0
@fleetop:conditions
0, 62, 43.21, 70.00, 25, 1500, 5000
2, 45, N/A, 400.00, [Not Supported], 1410, [N/A]
@fleetop:end
";
        let (tx, rx) = async_channel::bounded(1);
        block_on(stream("eval", "alex", &output[..], tx)).unwrap();
        let host = rx.try_recv().unwrap();
        assert_eq!(host.gpus_in_use(), 2);
        let [a, b] = &host.gpus[..] else { panic!() };
        assert_eq!(a.temperature_c, Some(45));
        assert_eq!(a.power_w, None);
        assert_eq!(a.power_limit_w, Some(400.));
        assert_eq!(a.fan_percent, None);
        assert_eq!(a.sm_clock_mhz, Some(1410));
        assert_eq!(a.memory_clock_mhz, None);
        assert_eq!(b.memory_clock_mhz, Some(5000));
        assert_eq!(b.fan_percent, Some(25));
        assert_eq!(b.power_w, Some(43.21));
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

    #[test]
    fn collection_failures_are_live_observations_not_empty_devices() {
        let output = b"@fleetop:gpu\nsh: nvidia-smi: not found\n@fleetop:gpu-status 127\n@fleetop:end\n@fleetop:gpu\nFailed to initialize NVML\n@fleetop:gpu-status 9\n@fleetop:end\n@fleetop:gpu\nNo devices were found\n@fleetop:gpu-status 6\n@fleetop:end\n@fleetop:gpu\n@fleetop:gpu-status 0\n@fleetop:end\n";
        let (tx, rx) = async_channel::bounded(4);
        block_on(stream("lab", "lee", &output[..], tx)).unwrap();
        for expected in [vec![], vec![Vendor::Nvidia], vec![], vec![]] {
            let host = rx.try_recv().unwrap();
            assert!(host.live());
            assert_eq!(host.vendor_errors, expected);
        }
    }

    #[test]
    fn only_device_rows_in_the_gpu_section_count_as_physical_gpus() {
        let output = b"@fleetop:gpu\n0, NVIDIA T4, 12, 500, 16384\n@fleetop:gpu-status 0\n@fleetop:process\n125, lee, 1, 2, 3\n@fleetop:end\n";
        let (tx, rx) = async_channel::bounded(1);
        block_on(stream("eval", "alex", &output[..], tx)).unwrap();
        let host = rx.try_recv().unwrap();
        assert_eq!(host.gpus.len(), 1);
        assert_eq!(host.gpus[0].model, "NVIDIA T4");
    }

    #[test]
    fn successive_frames_replace_physical_readings_and_discard_a_partial_frame() {
        let output = b"login banner
@fleetop:gpu
2, NVIDIA A100, [N/A], 4100, 40960, Enabled
3, NVIDIA L4, 70, 2048, 23034, [N/A]
@fleetop:gpu-status 0
@fleetop:end
@fleetop:gpu
2, NVIDIA A100, 8, [Not Supported], 40960, Disabled
@fleetop:gpu-status 0
@fleetop:end
@fleetop:gpu
2, NVIDIA A100, 99, 45, 40960, Disabled
";
        let (tx, rx) = async_channel::bounded(3);
        block_on(stream("train", "lee", &output[..], tx)).unwrap();
        let first = rx.try_recv().unwrap();
        assert_eq!(first.alias, "train");
        assert_eq!(first.ssh_user, "lee");
        assert_eq!(first.gpus.len(), 2);
        let gpu = &first.gpus[0];
        assert_eq!(gpu.index, "2");
        assert_eq!(gpu.model, "NVIDIA A100");
        assert!(gpu.mig_enabled);
        assert_eq!(gpu.utilization, None);
        assert_eq!(gpu.memory.used_mib, Some(4100));
        assert_eq!(gpu.memory.total_mib, Some(40960));
        let next = rx.try_recv().unwrap();
        assert_eq!(next.gpus.len(), 1);
        assert_eq!(next.gpus[0].utilization, Some(8));
        assert!(!next.gpus[0].mig_enabled);
        assert_eq!(next.gpus[0].memory.used_mib, None);
        assert!(rx.try_recv().is_err());
    }
}
