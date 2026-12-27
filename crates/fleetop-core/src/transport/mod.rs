mod traffic;
pub(crate) use traffic::Traffic;
#[cfg(windows)]
mod windows;
mod wire;

use async_io::Timer;
use async_process::Command;
#[cfg(not(windows))]
use async_process::{Child, ChildStderr, ChildStdin, ChildStdout};
use futures_lite::{AsyncRead, AsyncReadExt, future};
use std::{io, pin::pin, time::Duration};
#[cfg(windows)]
use windows::{ChildStderr, ChildStdin, ChildStdout, config_output, spawn_monitor};

fn command(alias: &str, resolve: bool) -> std::process::Command {
    // Never fall back to installed OpenSSH for an isolated inventory, even on
    // Windows where system executables can be found outside the supplied PATH.
    let program = std::env::var_os("FLEETOP_HOME").map_or_else(
        || std::path::PathBuf::from("ssh"),
        |dir| std::path::PathBuf::from(dir).join(format!("ssh{}", std::env::consts::EXE_SUFFIX)),
    );
    let mut cmd = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        #[cfg(target_os = "linux")]
        let parent = std::process::id();
        // ProxyJump children may try /dev/tty even when the parent uses BatchMode.
        // SAFETY: setsid is async-signal-safe; capture errno without allocating.
        unsafe {
            cmd.pre_exec(move || {
                // Check for parent exit between fork and installing the death signal.
                #[cfg(target_os = "linux")]
                {
                    if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) == -1 {
                        return Err(io::Error::last_os_error());
                    }
                    if libc::getppid() as u32 != parent {
                        return Err(io::ErrorKind::Interrupted.into());
                    }
                }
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
        "-o",
        "RemoteCommand=none",
    ]);
    if resolve {
        cmd.args(["-G", "--", alias]);
    } else {
        cmd.args(["--", alias, wire::COMMAND]);
    }
    cmd
}

fn cancellable(cmd: std::process::Command) -> Command {
    let mut cmd = Command::from(cmd);
    cmd.kill_on_drop(true);
    cmd
}

// macOS has no parent-death signal. Keep a reader in SSH's private session:
// EOF means the daemon exited or cancelled this monitor. Address the group,
// never a saved PID that may have been reused.
#[cfg(target_os = "macos")]
fn guard_session(cmd: &mut std::process::Command) -> io::Result<io::PipeWriter> {
    use std::os::{fd::AsRawFd, unix::process::CommandExt};
    let (reader, writer) = io::pipe()?;
    // SAFETY: runs after setsid. Only async-signal-safe calls before exec;
    // all non-stdio descriptors (including the writer) are close-on-exec.
    unsafe {
        cmd.pre_exec(move || match libc::fork() {
            -1 => Err(io::Error::last_os_error()),
            0 => {
                libc::close(1);
                libc::close(2);
                if libc::dup2(reader.as_raw_fd(), 0) != -1 {
                    let args = [
                        c"sh".as_ptr(),
                        c"-c".as_ptr(),
                        c"read -r end; kill -KILL 0".as_ptr(),
                        std::ptr::null(),
                    ];
                    libc::execve(
                        c"/bin/sh".as_ptr(),
                        args.as_ptr(),
                        [std::ptr::null()].as_ptr(),
                    );
                }
                libc::kill(0, libc::SIGKILL);
                libc::_exit(1);
            }
            _ => Ok(()),
        });
    }
    Ok(writer)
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

struct Monitor {
    #[cfg(not(windows))]
    _child: Child,
    #[cfg(windows)]
    _child: windows::MonitorChild,
    #[cfg(windows)]
    _job: std::os::windows::io::OwnedHandle,
    input: ChildStdin,
    output: ChildStdout,
    stderr: ChildStderr,
}

#[cfg(not(windows))]
fn spawn_monitor(mut cmd: Command) -> io::Result<Monitor> {
    use std::process::Stdio;
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    Ok(Monitor {
        input: child.stdin.take().unwrap(),
        output: child.stdout.take().unwrap(),
        stderr: child.stderr.take().unwrap(),
        _child: child,
    })
}

#[cfg(not(windows))]
async fn config_output(mut cmd: Command) -> io::Result<std::process::Output> {
    cmd.output().await
}

pub(crate) struct Resolved {
    pub fingerprint: [u8; 32],
    user: String,
    #[cfg(windows)]
    executable: Option<std::ffi::OsString>,
}

pub(crate) async fn resolve(alias: &str) -> io::Result<Resolved> {
    let resolved = connecting(config_output(cancellable(command(alias, true)))).await?;
    #[cfg(windows)]
    let (config, executable) = resolved;
    #[cfg(not(windows))]
    let config = resolved;
    if !config.status.success() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            String::from_utf8_lossy(&config.stderr).trim(),
        ));
    }
    // Compare all effective options without retaining credentials or proxy commands.
    Ok(Resolved {
        fingerprint: crate::inventory::fingerprint(&config.stdout),
        user: login(&config.stdout)?,
        #[cfg(windows)]
        executable,
    })
}

pub async fn run(
    alias: &str,
    resolved: Resolved,
    script: &str,
    traffic: &Traffic,
    consume: impl AsyncFnOnce(String, wire::Output, traffic::Metered<ChildStdin>) -> io::Result<()>,
) -> io::Result<()> {
    let cmd = command(alias, false);
    #[cfg(target_os = "macos")]
    let (cmd, _guard) = {
        let mut cmd = cmd;
        let guard = guard_session(&mut cmd)?;
        (cmd, guard)
    };
    let monitor = spawn_monitor(
        cancellable(cmd),
        #[cfg(windows)]
        resolved.executable,
    )?;
    with_diagnostics(monitor.stderr, async move {
        // Meter the pipes outside both codecs, including later stream controls.
        let mut input = traffic.meter(monitor.input);
        let output = connecting(wire::start(
            &mut input,
            traffic.meter(monitor.output),
            script,
        ))
        .await?;
        consume(resolved.user, output, input).await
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
    if let Err(error) = &result
        && matches!(
            error.kind(),
            io::ErrorKind::TimedOut | io::ErrorKind::InvalidData
        )
    {
        return result;
    }
    if let Some(line) = String::from_utf8_lossy(&tail).trim().lines().next_back() {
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
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "ssh -G returned no user"))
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
        assert!(args.ends_with(&["--", "train", wire::COMMAND]));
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
