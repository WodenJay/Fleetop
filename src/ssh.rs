mod config;
pub mod terminal;

use async_process::{Child, ChildStdout};
use futures_lite::AsyncWriteExt;
use std::{
    io,
    process::{Command, Stdio},
};

pub fn discover() -> Vec<String> {
    std::env::home_dir().map_or_else(Vec::new, |home| config::aliases(&home))
}

fn command(alias: &str, resolve: bool) -> Command {
    let mut cmd = Command::new("ssh");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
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
        cmd.args(["--", alias, "sh", "-s"]);
    }
    cmd
}

pub struct Session {
    pub user: String,
    pub output: ChildStdout,
    _child: Child,
}

pub async fn open(alias: &str, script: &str) -> io::Result<Session> {
    let config = async_process::Command::from(command(alias, true))
        .kill_on_drop(true)
        .output()
        .await?;
    if !config.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&config.stderr).trim(),
        ));
    }
    let user = login(&config.stdout)?;
    let mut child = async_process::Command::from(command(alias, false))
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    input
        .write_all(script.replace("\r\n", "\n").as_bytes())
        .await?;
    input.close().await?;
    Ok(Session {
        user,
        output: child.stdout.take().unwrap(),
        _child: child,
    })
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
    fn monitoring_is_unattended_and_targets_the_alias_directly() {
        let command = command("train", false);
        let args = command
            .get_args()
            .map(|a| a.to_str().unwrap())
            .collect::<Vec<_>>();
        assert!(args.contains(&"BatchMode=yes"));
        assert!(args.contains(&"ConnectTimeout=5"));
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
