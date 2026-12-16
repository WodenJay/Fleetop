use super::Monitor;
use async_process::{Child, Command};
use blocking::Unblock;
use futures_lite::{AsyncReadExt, future};
use std::{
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
    let child = cmd
        .stdin(stdin)
        .stdout(stdout_write)
        .stderr(stderr_write)
        .spawn()?;
    Ok((
        child,
        Unblock::with_capacity(stdout_capacity, stdout),
        Unblock::with_capacity(DEFAULT_PIPE_CAPACITY, stderr),
    ))
}

pub(super) async fn config_output(cmd: Command) -> io::Result<Output> {
    let (mut child, mut out, mut err) = spawn(cmd, Stdio::null(), DEFAULT_PIPE_CAPACITY)?;
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let (status, _) = future::try_zip(
        child.status(),
        future::try_zip(out.read_to_end(&mut stdout), err.read_to_end(&mut stderr)),
    )
    .await?;
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

pub(super) fn spawn_monitor(cmd: Command) -> io::Result<Monitor> {
    let (read, write) = io::pipe()?;
    let (child, output, stderr) = spawn(cmd, read.into(), 64 * 1024)?;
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
            let mut monitor = spawn_monitor(cmd)?;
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
    fn config_drains_both_streams_and_preserves_exit_code() {
        let cmd = powershell(
            "[Console]::Error.Write('e' * 131072); [Console]::Out.Write('x' * 131072); exit 7",
        );
        let output = block_on(connecting(config_output(cmd))).unwrap();
        assert_eq!(output.status.code(), Some(7));
        assert_eq!(output.stdout, vec![b'x'; 131072]);
        assert_eq!(output.stderr, vec![b'e'; 131072]);
    }
}
