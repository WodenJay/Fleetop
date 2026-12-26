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

use crate::daemon::Monitoring;

pub(super) fn streaming_script(monitoring: Monitoring) -> String {
    let schedule = scheduled_script(super::SAMPLE_INTERVAL.as_secs(), monitoring);
    let gate = include_str!("stream.sh");
    format!("{schedule}\n{gate}")
}

fn scheduled_script(interval: u64, monitoring: Monitoring) -> String {
    let round = round_script(monitoring, "").replace('\'', r#"'\''"#);
    let schedule = include_str!("schedule.sh");
    format!("interval={interval}\nround='{round}'\n{schedule}")
}

#[cfg(all(test, target_os = "linux"))]
fn script() -> String {
    assemble("")
}

#[cfg(all(test, target_os = "linux"))]
fn assemble(extra_sources: &str) -> String {
    round_script(Monitoring::Both, extra_sources)
}

fn round_script(monitoring: Monitoring, extra_sources: &str) -> String {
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
    let sample =
        include_str!("sample.sh").replace("# PROCESS_READER", include_str!("processes.py"));
    let cpu = u8::from(monitoring.cpu());
    let (sources, extra_sources) = if monitoring.gpu() {
        (SOURCES, extra_sources)
    } else {
        ("    :", "")
    };
    format!("export fleetop_cpu={cpu}\nsources() {{\n{sources}\n{extra_sources}\n}}\n{sample}")
}

#[cfg(all(test, target_os = "linux"))]
const JOB_PID: u32 = 12345;

#[cfg(all(test, target_os = "linux"))]
fn sample_tools(script: &str, tools: &[(&str, Option<&str>)], count: usize) -> Vec<Snapshot> {
    use super::stream;
    use futures_lite::future;
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
        process::Command,
    };

    let dir = crate::support::Home::new();
    let ps = r#"case "$*" in
    -e*) echo "$JOB_PID lee" ;;
    *user*pcpu*) echo "$JOB_PID 1000 lee 25 60" ;;
    *user*) echo "$JOB_PID 1000 lee 60" ;;
    *-q*) exit 1 ;;
    *pcpu*) echo "$JOB_PID 25 60" ;;
    *) echo "$JOB_PID 60" ;;
esac"#;
    for &(name, body) in [("ps", Some(ps))].iter().chain(tools) {
        if let Some(body) = body {
            let path = dir.path().join(name);
            fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    // Both shell discovery and Python's shutil.which must see only fixture vendor tools.
    for name in [
        "awk", "cat", "grep", "od", "python3", "sh", "sleep", "timeout", "tr",
    ] {
        if !tools.iter().any(|(tool, _)| *tool == name) {
            symlink(format!("/usr/bin/{name}"), dir.path().join(name)).unwrap();
        }
    }
    // Keep the sampler's process details separate from the TPU descriptor scan.
    let metrics = dir.path().join("metrics");
    let job = metrics.join(JOB_PID.to_string());
    fs::create_dir_all(&job).unwrap();
    fs::create_dir(metrics.join("42")).unwrap();
    fs::write(job.join("status"), b"Uid:\t1000\t1000\t1000\t1000\n").unwrap();
    fs::write(job.join("cmdline"), b"python\0train.py\0").unwrap();
    fs::write(
        job.join("stat"),
        format!("{JOB_PID} (python) S {}987\n", "0 ".repeat(18)),
    )
    .unwrap();
    for (name, body) in [
        ("stat", "cpu 1 2 3 4 5 6 7 8\n"),
        ("loadavg", "0.5 0.2 0.1\n"),
        ("uptime", "5623.45 6622.3\n"),
        ("meminfo", "MemTotal: 8192 kB\nMemAvailable: 3072 kB\n"),
        ("utmp", "lee\n"),
    ] {
        fs::write(metrics.join(name), body).unwrap();
    }
    let script = script
        .replace("/proc/", "metrics/")
        .replace("/sys/", "sys/")
        .replace("/var/run/utmp", "metrics/utmp")
        .replace("Path('/proc')", "Path('proc')")
        .replace("Path('/sys')", "Path('sys')");
    let output = Command::new("/bin/sh")
        .current_dir(dir.path())
        .env_clear()
        .env("HOME", dir.path())
        .env("TMPDIR", dir.path())
        .env("PATH", dir.path())
        .env("JOB_PID", JOB_PID.to_string())
        .args([
            "-c",
            &format!(
                r#"export FRAME=0
getconf() {{ echo 8; }}
users() {{ cat "$1"; }}
while [ "$FRAME" -lt {count} ]; do
    FRAME=$((FRAME+1))
    {script}
done"#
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

    const AMD_JOB: &str = r#"    collect amd <<'AMD'
echo '0, MI250X, 42, -, 64000, -, die-a'
echo '@fleetop:process'
echo "job 0 $JOB_PID -"
AMD
"#;

    #[test]
    fn single_resource_rounds_keep_ram_and_only_sample_requested_metrics() {
        let cpu = round_script(Monitoring::CpuOnly, AMD_JOB);
        let host = sample_tools(&cpu, &[], 1).pop().unwrap();
        assert_eq!(host.cores, Some(8));
        assert_eq!(host.ram.used_mib, Some(5));
        assert!(host.gpus.is_empty());

        let gpu = round_script(Monitoring::GpuOnly, AMD_JOB);
        for tools in [vec![], vec![("python3", None)]] {
            let host = sample_tools(&gpu, &tools, 1).pop().unwrap();
            assert_eq!(host.ram.used_mib, Some(5));
            assert_eq!(host.uptime_secs, Some(5623));
            assert_eq!(host.logged_in.unwrap(), ["lee"]);
            assert_eq!(host.cores, None);
            assert_eq!(host.load, None);
            assert!(host.cpu.processes.is_none());
            let jobs = host.processes.unwrap();
            assert_eq!(jobs[0].command_text(), Some("python train.py"));
            assert_eq!(jobs[0].cpu_percent, None);
            assert_eq!(jobs[0].runtime_secs, Some(60));
        }
    }

    #[test]
    fn full_task_list_survives_multiline_names_and_long_job_arguments() {
        let extra = format!(
            r#"
    printf '%s (a) b\nc) S ' 42 > metrics/42/stat
    printf '0 %.0s' 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 >> metrics/42/stat
    echo 654 >> metrics/42/stat
    printf '%04096d\000two words\000' 1 > "metrics/$JOB_PID/cmdline"
{AMD_JOB}"#
        );
        let host = sample_tools(&assemble(&extra), &[], 1).pop().unwrap();
        let tasks = host.cpu.processes.unwrap();
        assert_eq!(tasks.len(), 2);
        let other = tasks.iter().find(|p| p.pid == 42).unwrap();
        assert_eq!(other.program, "a) b?c");
        let jobs = host.processes.unwrap();
        assert_eq!(jobs[0].start_ticks, Some(987));
        assert_eq!(jobs[0].command_text().unwrap().len(), 4106);
        assert_eq!(jobs[0].cpu_percent, Some(25.));
        assert_eq!(jobs[0].runtime_secs, Some(60));
    }

    #[test]
    fn pid_reuse_during_ps_cannot_attach_the_replacement_command() {
        let ps = r#"
            case "$*" in
                -e*) exit 0 ;;
                *user*) owner="1000 lee " ;;
            esac
            cd "$HOME" || exit 1
            /bin/mv "metrics/$JOB_PID" metrics/original
            /bin/mv metrics/42 "metrics/$JOB_PID"
            echo "$JOB_PID ${owner}25 60"
        "#;
        let script = assemble(&format!(
            r#"
    cat "metrics/$JOB_PID/stat" > metrics/42/stat
    cat "metrics/$JOB_PID/status" > metrics/42/status
    printf 'replacement\000' > metrics/42/cmdline
{AMD_JOB}"#
        ));
        for tools in [
            vec![("ps", Some(ps))],
            vec![("ps", Some(ps)), ("python3", None)],
        ] {
            let host = sample_tools(&script, &tools, 1).pop().unwrap();
            let jobs = host.processes.unwrap();
            assert_eq!(jobs[0].command_text(), Some("python train.py"));
            assert_eq!(jobs[0].devices.len(), 1);
        }
    }

    #[test]
    fn shell_keeps_device_usage_without_attributing_a_changed_login() {
        let ps = r#"
            case "$*" in
                -e*) exit 0 ;;
                *) echo "$JOB_PID 1001 other 25 60" ;;
            esac
        "#;
        let tools = [("ps", Some(ps)), ("python3", None)];
        let host = sample_tools(&assemble(AMD_JOB), &tools, 1).pop().unwrap();
        let jobs = host.processes.unwrap();
        assert_eq!(jobs[0].devices.len(), 1);
        assert!(jobs[0].user.is_none());
        assert!(jobs[0].command_text().is_none());
    }

    #[test]
    fn unavailable_reader_falls_back_without_mixing_partial_identity() {
        let script = assemble(AMD_JOB);
        let broken =
            "cat <&3 >/dev/null; echo '@fleetop:process'; echo \"ps $JOB_PID wrong 1 1\"; exit 1";
        for python in [None, Some(broken), Some("sleep 5")] {
            let host = sample_tools(&script, &[("python3", python)], 1)
                .pop()
                .unwrap();
            let jobs = host.processes.unwrap();
            assert_eq!(jobs[0].user.as_deref(), Some("lee"));
            assert_eq!(jobs[0].command_text(), Some("python train.py"));
            assert_eq!(host.cpu.processes.unwrap()[0].program, "python");
        }
    }

    #[test]
    fn linux_collector_joins_fixture_process_and_host_metrics_in_one_frame() {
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
        let script = assemble(&format!(
            r#"{AMD_JOB}
    collect ascend <<'ASCEND'
echo '0:0, 910B, 0, -, -'
if [ "$FRAME" = 1 ]; then sleep 10; fi
echo '@fleetop:process'
echo 'gpu 0:0'
ASCEND
"#
        ));
        let mut frames = sample_tools(&script, &[("nvidia-smi", Some(nvidia))], 2).into_iter();
        let mut host = Snapshot::default();
        host.observe(frames.next().unwrap());
        assert_eq!(host.ram.used_mib, Some(5));
        assert_eq!(host.uptime_secs, Some(5623));
        assert_eq!(host.cores, Some(8));
        let cpu = &host.cpu.processes.as_ref().unwrap()[0];
        assert_eq!(cpu.pid, JOB_PID);
        assert_eq!(cpu.program, "python");
        assert_eq!(host.logged_in.as_ref().unwrap(), &["lee"]);
        assert_eq!(host.gpus[0].temperature_c, Some(71));
        let jobs = host.processes.as_ref().unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].pid, JOB_PID);
        assert_eq!(host.vendor_errors, [Vendor::Ascend]);
        assert_eq!(host.gpus.len(), 3);
        assert!(host.gpus[1].idle());
        assert_eq!(host.gpus[2].id.vendor, Vendor::Amd);
        assert_eq!(jobs[0].devices.len(), 2);
        assert_eq!(jobs[0].devices[0].mib, Some(500));
        assert_eq!(jobs[0].memory_mib(), None);
        assert_eq!(jobs[0].user.as_deref(), Some(cpu.user.as_str()));
        assert_eq!(jobs[0].start_ticks, Some(987));
        assert_eq!(jobs[0].command_text(), Some("python train.py"));
        host.observe(frames.next().unwrap());
        assert_eq!(host.vendor_errors, [Vendor::Nvidia]);
        assert_eq!(host.gpus_in_use(), 2);
        assert!(!host.gpus[1].idle());
        assert_eq!(host.free_gpus(), 1);
        assert_eq!(host.gpus[3].index, "0:0");
        assert_eq!(host.gpus[2].utilization_history.len(), 2);
    }
}
