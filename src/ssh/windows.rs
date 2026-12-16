mod console;

use super::Monitor;
use async_process::{Child, Command};
use blocking::Unblock;
use futures_lite::{AsyncReadExt, future};
use std::{
    ffi::OsString,
    io,
    process::{Output, Stdio},
};

// async-process defaults to 8 MiB per Windows stream. Bound the read-ahead,
// not the size of the script, configuration, or sample.
const DEFAULT_PIPE_CAPACITY: usize = 16 * 1024;
pub(super) type ChildStdin = Unblock<io::PipeWriter>;
pub(super) type ChildStdout = Unblock<io::PipeReader>;
pub(super) type ChildStderr = Unblock<io::PipeReader>;

fn spawn(
    mut cmd: Command,
    stdin: Stdio,
    stdout_capacity: usize,
) -> io::Result<(Child, ChildStdout, ChildStderr)> {
    let (stdout, stdout_write) = io::pipe()?;
    let (stderr, stderr_write) = io::pipe()?;
    // Drop the command's copies of the child handles before waiting for EOF.
    cmd.stdin(stdin).stdout(stdout_write).stderr(stderr_write);
    let _lock = crate::spawn_lock();
    let child = cmd.spawn()?;
    drop(cmd);
    Ok((
        child,
        Unblock::with_capacity(stdout_capacity, stdout),
        Unblock::with_capacity(DEFAULT_PIPE_CAPACITY, stderr),
    ))
}

pub(super) async fn config_output(cmd: Command) -> io::Result<(Output, Option<OsString>)> {
    let (mut child, mut out, mut err) = spawn(cmd, Stdio::null(), DEFAULT_PIPE_CAPACITY)?;
    let image = console::image(&child);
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
        image,
    ))
}

pub(super) enum MonitorChild {
    Compact { _process: console::Process },
    Standard { _child: Box<Child> },
}

pub(super) fn spawn_monitor(cmd: Command, image: Option<OsString>) -> io::Result<Monitor> {
    let (read, write) = io::pipe()?;
    let (child, output, stderr) = if let Some(image) = image {
        let (out, out_write) = io::pipe()?;
        let (err, err_write) = io::pipe()?;
        let process = console::launch(&cmd, &image, read, out_write, err_write)?;
        (
            MonitorChild::Compact { _process: process },
            Unblock::with_capacity(64 * 1024, out),
            Unblock::with_capacity(DEFAULT_PIPE_CAPACITY, err),
        )
    } else {
        let (child, out, err) = spawn(cmd, read.into(), 64 * 1024)?;
        (
            MonitorChild::Standard {
                _child: Box::new(child),
            },
            out,
            err,
        )
    };
    Ok(Monitor {
        _child: child,
        input: Unblock::with_capacity(DEFAULT_PIPE_CAPACITY, write),
        output,
        stderr,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::connecting;
    use futures_lite::future::block_on;

    fn powershell(script: &str) -> Command {
        let mut cmd = Command::new("powershell.exe");
        cmd.kill_on_drop(true)
            .args(["-NoProfile", "-NonInteractive", "-Command", script]);
        cmd
    }

    #[test]
    fn monitor_delivers_large_script_and_eof_before_reading_large_sample() {
        use futures_lite::AsyncWriteExt;

        let cmd = powershell("[Console]::Out.Write([Console]::In.ReadToEnd())");
        let script = vec![b'x'; 256 * 1024];
        let sample = block_on(connecting(async {
            let mut monitor = spawn_monitor(cmd, None)?;
            monitor.input.write_all(&script).await?;
            monitor.input.close().await?;
            let mut sample = Vec::new();
            monitor.output.read_to_end(&mut sample).await?;
            Ok(sample)
        }))
        .unwrap();
        assert_eq!(sample, script);
    }

    #[test]
    fn monitor_has_a_small_private_console_and_preserves_arguments() {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::*;

        const ALIAS: &str = "测试 space \\\"quoted\\\"\\";
        const FILTER: &str = "monitor_has_a_small_private_console";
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
        let (output, image) = block_on(connecting(config_output(cmd))).unwrap();
        assert!(image.is_some());
        assert_eq!(output.status.code(), Some(7));
        assert_eq!(output.stdout, vec![b'x'; 131072]);
        assert_eq!(output.stderr, vec![b'e'; 131072]);
    }
}
