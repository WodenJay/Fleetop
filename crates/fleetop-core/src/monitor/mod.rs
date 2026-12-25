mod collector;
mod frame;
mod gpu;
mod process;
mod system;

use crate::{model::Snapshot, transport};
use async_channel::Sender;
use async_io::Timer;
use futures_lite::future;
use futures_lite::{AsyncBufReadExt, AsyncRead, StreamExt, io::BufReader};
use std::{io, time::Duration};

const SAMPLE_INTERVAL: Duration = Duration::from_secs(10);

// Only recognized network and stream failures may be retried early.
pub(crate) fn failure(error: &io::Error) -> (&'static str, bool) {
    use io::ErrorKind::*;
    // OpenSSH reports connection failures on stderr, not as distinct exit codes.
    let detail = error.to_string();
    let message = match error.kind() {
        NotFound => "Client not found. Check your OpenSSH installation.",
        InvalidInput => "Check the host and user in your SSH config.",
        UnexpectedEof => return ("Connection closed.", true),
        InvalidData => "Could not read the server's response.",
        TimedOut => return ("Timed out waiting for the server.", true),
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
            return ("Host not found. Check the hostname and network.", true);
        }
        _ if detail.contains("Connection refused") => {
            return ("Connection refused. Check the SSH port.", true);
        }
        _ if detail.contains("Connection timed out") => return ("Connection timed out.", true),
        _ if detail.contains("No route to host") || detail.contains("Network is unreachable") => {
            return ("Server unreachable. Check your network.", true);
        }
        _ if detail.contains("connection closed")
            || detail.contains("Connection closed")
            || detail.contains("Connection lost")
            || detail.contains("Connection reset") =>
        {
            return ("Connection closed.", true);
        }
        _ => "Connection failed. Try connecting in a terminal.",
    };
    (message, false)
}

pub(crate) async fn run(
    alias: String,
    resolved: transport::Resolved,
    updates: Sender<Snapshot>,
) -> io::Result<()> {
    transport::run(
        &alias,
        resolved,
        &collector::script(),
        async |user, output| stream(&alias, &user, output, updates).await,
    )
    .await
}

pub async fn stream(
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
            // The first frame starts immediately. Later frames can spend a full
            // interval waiting before using the same collection budget.
            deadline.set_after(SAMPLE_INTERVAL + timeout);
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

#[cfg(test)]
mod tests {
    use super::*;
    use futures_lite::future::block_on;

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
        assert_eq!(failure(&err).0, "Timed out waiting for the server.");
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
            assert_eq!(failure(&io::Error::other(diagnostic)).0, message);
        }
    }
}
