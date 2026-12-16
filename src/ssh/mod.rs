mod config;
pub mod terminal;
#[cfg(windows)]
mod windows;

use async_io::Timer;
#[cfg(not(windows))]
use async_process::{Child, ChildStderr, ChildStdin, ChildStdout};
use futures_lite::{AsyncRead, AsyncReadExt, AsyncWriteExt, future};
use std::{io, pin::pin, process::Command, time::Duration};
#[cfg(windows)]
use windows::{Reader as ChildStdout, config_output, monitor};

pub fn discover() -> Vec<String> {
    if let Some(root) = crate::UI_SMOKE.get() {
        return config::aliases(Some(root), None);
    }
    #[cfg(windows)]
    let system =
        std::env::var_os("ProgramData").map(|dir| std::path::PathBuf::from(dir).join("ssh"));
    #[cfg(not(windows))]
    let system = Some(std::path::PathBuf::from("/etc/ssh"));
    config::aliases(std::env::home_dir().as_deref(), system.as_deref())
}

fn command(alias: &str, resolve: bool) -> Command {
    let mut cmd = Command::new("ssh");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // ProxyJump children may try /dev/tty even when the parent uses BatchMode.
        // SAFETY: setsid is async-signal-safe; capture errno without allocating.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    cmd.env("SSH_ASKPASS_REQUIRE", "never").args([
        "-T",
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=5",
        "-o",
        "ConnectionAttempts=1",
        "-o",
        "ClearAllForwardings=yes",
        "-o",
        "ServerAliveInterval=5",
        "-o",
        "ServerAliveCountMax=2",
    ]);
    if resolve {
        cmd.args(["-G", "--", alias]);
    } else {
        cmd.args(["-o", "RemoteCommand=none", "--", alias, "sh", "-s"]);
    }
    cmd
}

async fn connecting<T>(work: impl Future<Output = io::Result<T>>) -> io::Result<T> {
    future::or(work, async {
        Timer::after(Duration::from_secs(10)).await;
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "SSH setup timed out",
        ))
    })
    .await
}

#[cfg(not(windows))]
fn monitor(cmd: Command) -> io::Result<(Child, ChildStdin, ChildStdout, ChildStderr)> {
    use std::process::Stdio;
    let mut child = async_process::Command::from(cmd)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let input = child.stdin.take().unwrap();
    let output = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    Ok((child, input, output, stderr))
}

#[cfg(not(windows))]
async fn config_output(cmd: Command) -> io::Result<std::process::Output> {
    async_process::Command::from(cmd)
        .kill_on_drop(true)
        .output()
        .await
}

pub async fn run(
    alias: &str,
    script: &str,
    consume: impl AsyncFnOnce(String, ChildStdout) -> io::Result<()>,
) -> io::Result<()> {
    let config = connecting(config_output(command(alias, true))).await?;
    if !config.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&config.stderr).trim(),
        ));
    }
    let user = login(&config.stdout)?;
    drop(config); // Don't retain ssh -G output for the lifetime of the session.
    let (_child, mut input, output, stderr) = monitor(command(alias, false))?;
    with_diagnostics(stderr, async move {
        connecting(async move {
            input
                .write_all(script.replace("\r\n", "\n").as_bytes())
                .await?;
            input.close().await
        })
        .await?;
        consume(user, output).await
    })
    .await
}

// Drain while writing the script and consuming stdout. A proxy can keep stderr
// open after stdout closes, so only allow a short grace period for the last line.
async fn with_diagnostics(
    mut stderr: impl AsyncRead + Unpin,
    work: impl Future<Output = io::Result<()>>,
) -> io::Result<()> {
    let mut tail = Vec::new();
    let mut work = pin!(work);
    let result = {
        let mut drain = pin!(async {
            let mut buf = [0; 4096];
            while let Ok(n) = stderr.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                tail.extend_from_slice(&buf[..n]);
                tail.drain(..tail.len().saturating_sub(1024));
                future::yield_now().await;
            }
        });
        if let Some(result) = future::or(async { Some((&mut work).await) }, async {
            (&mut drain).await;
            None
        })
        .await
        {
            future::or(drain, async {
                Timer::after(Duration::from_millis(200)).await;
            })
            .await;
            result
        } else {
            work.await
        }
    };
    if let Some(line) = String::from_utf8_lossy(&tail).trim().lines().next_back()
        && !matches!(&result, Err(e) if e.kind() == io::ErrorKind::TimedOut)
    {
        return Err(io::Error::other(line.to_owned()));
    }
    result?;
    Err(io::Error::other("SSH connection closed"))
}

fn login(config: &[u8]) -> io::Result<String> {
    String::from_utf8_lossy(config)
        .lines()
        .find_map(|line| line.strip_prefix("user "))
        .map(str::trim)
        .filter(|user| !user.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "ssh -G returned no user"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_reports_the_final_diagnostic_after_verbose_output() {
        let stderr = format!(
            "{}\r\nPermission denied (publickey).\r\n",
            "x".repeat(256 * 1024)
        );
        let result =
            futures_lite::future::block_on(with_diagnostics(stderr.as_bytes(), async { Ok(()) }));
        assert_eq!(
            result.unwrap_err().to_string(),
            "Permission denied (publickey)."
        );
    }

    #[test]
    fn monitoring_is_unattended_and_targets_the_alias_directly() {
        let command = command("train", false);
        let args = command
            .get_args()
            .map(|a| a.to_str().unwrap())
            .collect::<Vec<_>>();
        assert!(args.contains(&"BatchMode=yes"));
        assert!(args.contains(&"ConnectTimeout=5"));
        assert!(args.contains(&"RemoteCommand=none"));
        assert!(command.get_envs().any(|(key, value)| key == "SSH_ASKPASS_REQUIRE" && value == Some("never".as_ref())));
        assert!(args.ends_with(&["--", "train", "sh", "-s"]));
    }

    #[test]
    fn same_hostname_uses_each_alias_effective_login() {
        let train = b"host train\r\nuser lee\r\nhostname cluster.example\r\n";
        let eval = b"host eval\nuser alex\nhostname cluster.example\n";
        assert_eq!(login(train).unwrap(), "lee");
        assert_eq!(login(eval).unwrap(), "alex");
        assert!(login(b"hostname cluster.example\n").is_err());
    }
}
