mod console;

use super::Monitor;
use async_process::{Child, Command};
use blocking::Unblock;
use futures_lite::{AsyncReadExt, future};
use std::{
    ffi::OsString,
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    process::{Output, Stdio},
};

// async-process defaults to 8 MiB per Windows stream. Bound the read-ahead,
// not the size of the script, configuration, or sample.
const DEFAULT_PIPE_CAPACITY: usize = 16 * 1024;
pub(super) type ChildStdin = Unblock<io::PipeWriter>;
pub(super) type ChildStdout = Unblock<io::PipeReader>;
pub(super) type ChildStderr = Unblock<io::PipeReader>;

fn output_pipe(capacity: usize) -> io::Result<(Unblock<io::PipeReader>, io::PipeWriter)> {
    let (reader, writer) = io::pipe()?;
    Ok((Unblock::with_capacity(capacity, reader), writer))
}

fn spawn(
    mut cmd: Command,
    stdin: Stdio,
    stdout: io::PipeWriter,
    stderr: io::PipeWriter,
) -> io::Result<Child> {
    // Drop the command's copies of the child handles before waiting for EOF.
    cmd.stdin(stdin).stdout(stdout).stderr(stderr);
    crate::process::spawn_async(&mut cmd)
}

pub(super) async fn config_output(cmd: Command) -> io::Result<(Output, Option<OsString>)> {
    let (mut out, stdout) = output_pipe(DEFAULT_PIPE_CAPACITY)?;
    let (mut err, stderr) = output_pipe(DEFAULT_PIPE_CAPACITY)?;
    let mut child = spawn(cmd, Stdio::null(), stdout, stderr)?;
    let executable = console::executable_path(&child);
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let (status, _) = future::try_zip(
        child.status(),
        future::try_zip(out.read_to_end(&mut stdout), err.read_to_end(&mut stderr)),
    )
    .await?;
    Ok((
        Output {
            status,
            stdout,
            stderr,
        },
        executable,
    ))
}

pub(super) enum MonitorChild {
    Compact { _process: console::Process },
    Standard { _child: Box<Child> },
}

// Drop handlers cannot reap a collector when the resident itself is killed.
// Bind only the monitoring subtree, never an independently launched client.
fn monitor_job(child: &MonitorChild) -> io::Result<OwnedHandle> {
    use windows_sys::Win32::System::JobObjects::*;
    let process = match child {
        MonitorChild::Compact { _process } => _process.0.as_raw_handle(),
        MonitorChild::Standard { _child } => _child.as_raw_handle(),
    };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: the unnamed job is owned here, child holds the process handle,
    // and the limits buffer is valid for the duration of the synchronous call.
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = OwnedHandle::from_raw_handle(job);
        if SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        ) == 0
            || AssignProcessToJobObject(job.as_raw_handle(), process) == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }
}

pub(super) fn spawn_monitor(cmd: Command, mut executable: Option<OsString>) -> io::Result<Monitor> {
    loop {
        let (read, write) = io::pipe()?;
        let (output, stdout) = output_pipe(64 * 1024)?;
        let (stderr, err) = output_pipe(DEFAULT_PIPE_CAPACITY)?;
        let child = if let Some(path) = executable.take() {
            // An execution alias may work only through PATH. Fall back once with
            // fresh pipes, strictly before a child exists (never retry authentication).
            let Ok(process) = console::launch(&cmd, &path, read, stdout, err) else {
                continue;
            };
            MonitorChild::Compact { _process: process }
        } else {
            MonitorChild::Standard {
                _child: Box::new(spawn(cmd, read.into(), stdout, err)?),
            }
        };
        return Ok(Monitor {
            _job: monitor_job(&child)?,
            _child: child,
            input: Unblock::with_capacity(DEFAULT_PIPE_CAPACITY, write),
            output,
            stderr,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::connecting;
    use futures_lite::future::block_on;

    fn powershell(script: &str) -> Command {
        use async_process::windows::CommandExt;
        let mut cmd = Command::new("powershell.exe");
        cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        cmd.kill_on_drop(true)
            .args(["-NoProfile", "-NonInteractive", "-Command", script]);
        cmd
    }

    #[test]
    fn monitor_delivers_large_script_and_eof_before_reading_large_sample() {
        use futures_lite::AsyncWriteExt;

        let (_, executable) = block_on(connecting(config_output(powershell("exit 0")))).unwrap();
        let dir = crate::support::Home::new();
        let missing = dir.path().join("missing.exe");
        for path in [executable.unwrap(), missing.into()] {
            let cmd = powershell("[Console]::Out.Write([Console]::In.ReadToEnd())");
            let script = vec![b'x'; 256 * 1024];
            let sample = block_on(connecting(async {
                let mut monitor = spawn_monitor(cmd, Some(path))?;
                monitor.input.write_all(&script).await?;
                monitor.input.close().await?;
                let mut sample = Vec::new();
                monitor.output.read_to_end(&mut sample).await?;
                Ok(sample)
            }))
            .unwrap();
            assert_eq!(sample, script);
        }
    }

    #[test]
    fn monitor_requests_small_buffer_and_preserves_arguments() {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::*;

        const ALIAS: &str = "测试 space \\\"quoted\\\"\\";
        const FILTER: &str = "monitor_requests_small_buffer";
        if std::env::args().nth(1).as_deref() == Some(FILTER)
            && std::env::args().nth(2).as_deref() == Some("--skip")
        {
            assert_eq!(std::env::var("SSH_ASKPASS_REQUIRE").unwrap(), "never");
            assert_eq!(std::env::args().next_back().unwrap(), ALIAS);
            let mut info = STARTUPINFOW::default();
            // SAFETY: the API fills a valid STARTUPINFOW.
            unsafe { GetStartupInfoW(&mut info) };
            assert_ne!(info.dwFlags & STARTF_USECOUNTCHARS, 0);
            assert_eq!((info.dwXCountChars, info.dwYCountChars), (80, 25));
            return;
        }
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        cmd.creation_flags(CREATE_NO_WINDOW)
            .env("SSH_ASKPASS_REQUIRE", "never")
            .args([FILTER, "--skip", ALIAS]);
        let mut monitor = spawn_monitor(
            Command::from(cmd),
            Some(std::env::current_exe().unwrap().into()),
        )
        .unwrap();
        let mut stdout = String::new();
        block_on(connecting(monitor.output.read_to_string(&mut stdout))).unwrap();
        assert!(stdout.contains("1 passed"), "{stdout}");
    }

    #[test]
    fn config_drains_both_streams_and_preserves_exit_code() {
        let cmd = powershell(
            "[Console]::Error.Write('e' * 131072); [Console]::Out.Write('x' * 131072); exit 7",
        );
        let (output, _) = block_on(connecting(config_output(cmd))).unwrap();
        assert_eq!(output.status.code(), Some(7));
        assert_eq!(output.stdout, vec![b'x'; 131072]);
        assert_eq!(output.stderr, vec![b'e'; 131072]);
    }
}
