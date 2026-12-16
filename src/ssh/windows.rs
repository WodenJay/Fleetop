use async_process::Child;
use blocking::Unblock;
use futures_lite::{AsyncReadExt, future};
use std::{
    io,
    process::{Command, Output, Stdio},
};

// async-process defaults to 8 MiB per Windows stream. Bound the read-ahead,
// not the size of the script, configuration, or sample.
const SMALL_BUFFER: usize = 16 * 1024;
pub(super) type Reader = Unblock<io::PipeReader>;

fn spawn(
    cmd: Command,
    stdin: Stdio,
    stdout_capacity: usize,
) -> io::Result<(Child, Reader, Reader)> {
    let (stdout, out) = io::pipe()?;
    let (stderr, err) = io::pipe()?;
    // Drop the command's copies of the child handles before waiting for EOF.
    let child = async_process::Command::from(cmd)
        .kill_on_drop(true)
        .stdin(stdin)
        .stdout(out)
        .stderr(err)
        .spawn()?;
    Ok((
        child,
        Unblock::with_capacity(stdout_capacity, stdout),
        Unblock::with_capacity(SMALL_BUFFER, stderr),
    ))
}

pub(super) async fn config_output(cmd: Command) -> io::Result<Output> {
    let (mut child, mut out, mut err) = spawn(cmd, Stdio::null(), SMALL_BUFFER)?;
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

pub(super) fn monitor(
    cmd: Command,
) -> io::Result<(Child, Unblock<io::PipeWriter>, Reader, Reader)> {
    let (read, write) = io::pipe()?;
    let (child, stdout, stderr) = spawn(cmd, read.into(), 64 * 1024)?;
    Ok((
        child,
        Unblock::with_capacity(SMALL_BUFFER, write),
        stdout,
        stderr,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::connecting;
    use futures_lite::future::block_on;
    use std::process::Command;

    fn powershell(script: &str) -> Command {
        let mut cmd = Command::new("powershell.exe");
        cmd.args(["-NoProfile", "-NonInteractive", "-Command", script]);
        cmd
    }

    #[test]
    fn monitor_delivers_large_script_and_eof_before_reading_large_sample() {
        use futures_lite::AsyncWriteExt;

        let cmd = powershell("[Console]::Out.Write([Console]::In.ReadToEnd())");
        let script = vec![b'x'; 256 * 1024];
        let sample = block_on(connecting(async {
            let (_child, mut input, mut output, _err) = monitor(cmd)?;
            input.write_all(&script).await?;
            input.close().await?;
            let mut sample = Vec::new();
            output.read_to_end(&mut sample).await?;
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
