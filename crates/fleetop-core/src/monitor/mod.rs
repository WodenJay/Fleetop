mod collector;
mod frame;
mod gpu;
pub(crate) mod history;
mod process;
mod system;

use crate::{model::Snapshot, transport};
use async_channel::Sender;
use async_io::Timer;
use futures_lite::{AsyncBufReadExt, AsyncRead, StreamExt, io::BufReader};
use futures_lite::{AsyncWrite, AsyncWriteExt, future};
use std::{io, time::Duration};

const SAMPLE_INTERVAL: Duration = Duration::from_secs(10);

pub(crate) struct Failure {
    pub message: &'static str,
    pub transient: bool,
}

// Only recognized network and stream failures may be retried early.
pub(crate) fn failure(error: &io::Error) -> Failure {
    use io::ErrorKind::*;
    // OpenSSH reports connection failures on stderr, not as distinct exit codes.
    let transient = |message| Failure {
        message,
        transient: true,
    };
    let detail = error.to_string();
    let message = match error.kind() {
        NotFound => "Client not found. Check your OpenSSH installation.",
        InvalidInput => "Check the host and user in your SSH config.",
        UnexpectedEof => return transient("Connection closed."),
        InvalidData => "Could not read the server's response.",
        TimedOut => return transient("Timed out waiting for the server."),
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
            return transient("Host not found. Check the hostname and network.");
        }
        _ if detail.contains("Connection refused") => {
            return transient("Connection refused. Check the SSH port.");
        }
        _ if detail.contains("Connection timed out") => return transient("Connection timed out."),
        _ if detail.contains("No route to host") || detail.contains("Network is unreachable") => {
            return transient("Server unreachable. Check your network.");
        }
        _ if detail.contains("connection closed")
            || detail.contains("Connection closed")
            || detail.contains("Connection lost")
            || detail.contains("Connection reset") =>
        {
            return transient("Connection closed.");
        }
        _ => "Connection failed. Try connecting in a terminal.",
    };
    Failure {
        message,
        transient: false,
    }
}

pub(crate) type Demand = async_channel::Receiver<Option<time::OffsetDateTime>>;

struct Control<'a> {
    input: &'a mut (dyn AsyncWrite + Unpin),
    demand: Demand,
}

impl Control<'_> {
    async fn send(&mut self, ticket: Option<time::OffsetDateTime>) -> io::Result<()> {
        let command = ticket.map_or_else(
            || "-\n".into(),
            |id| format!("+{}\n", id.unix_timestamp_nanos()),
        );
        self.input.write_all(command.as_bytes()).await?;
        self.input.flush().await
    }
}

pub(crate) enum Update {
    History(Box<history::History>),
    Ready(time::OffsetDateTime, Option<crate::stats::Range>),
    Sample(Box<Reading>),
}

#[derive(Default)]
pub(crate) struct Reading {
    pub latest: Snapshot,
    pub deferred: bool,
    trends: Vec<Snapshot>,
}

impl Reading {
    pub fn apply(self, host: &mut Snapshot) {
        for point in self.trends {
            host.observe_reading(point, true);
        }
        host.observe_reading(self.latest, self.deferred);
    }
}

pub(crate) async fn run(
    alias: String,
    resolved: transport::Resolved,
    monitoring: crate::daemon::Monitoring,
    traffic: &transport::Traffic,
    updates: Sender<Update>,
    connected: impl FnOnce() -> Demand,
) -> io::Result<()> {
    transport::run(
        &alias,
        resolved,
        &collector::streaming_script(monitoring),
        traffic,
        async |user, output, mut input| {
            read_frames(
                &alias,
                &user,
                output,
                async |event| updates.send(event).await.is_ok(),
                Some(Control {
                    input: &mut input,
                    demand: connected(),
                }),
                Duration::from_secs(15),
            )
            .await
        },
    )
    .await
}

pub async fn stream(
    alias: &str,
    user: &str,
    output: impl AsyncRead + Unpin,
    updates: Sender<Snapshot>,
) -> io::Result<()> {
    read_frames(
        alias,
        user,
        output,
        async |event| match event {
            Update::Sample(sample) if sample.trends.is_empty() => {
                updates.send(sample.latest).await.is_ok()
            }
            Update::Sample(sample) => {
                let mut host = Snapshot::default();
                sample.apply(&mut host);
                updates.send(host).await.is_ok()
            }
            Update::Ready(..) | Update::History(_) => true,
        },
        None,
        Duration::from_secs(15),
    )
    .await
}

async fn read_frames(
    alias: &str,
    user: &str,
    output: impl AsyncRead + Unpin,
    mut emit: impl AsyncFnMut(Update) -> bool,
    mut control: Option<Control<'_>>,
    timeout: Duration,
) -> io::Result<()> {
    enum Input {
        Demand(Option<time::OffsetDateTime>),
        Line(String),
    }

    let mut streaming = control.is_none();
    let mut budget = timeout;
    let mut deadline = Timer::after(timeout);
    let mut lines = BufReader::new(output).lines();
    let mut frames = frame::Frames::new(alias, user);
    loop {
        let change = async {
            let Some(control) = &control else {
                return future::pending().await;
            };
            Ok(control.demand.recv().await.ok().map(Input::Demand))
        };
        let read = async {
            lines
                .next()
                .await
                .transpose()
                .map(|line| line.map(Input::Line))
        };
        let expire = async {
            if !streaming {
                return future::pending().await;
            }
            (&mut deadline).await;
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "timed out waiting for a complete sample",
            ))
        };
        // Keep reading EOF and SSH errors even when no sample is due.
        let line = match future::or(change, future::or(expire, read)).await? {
            None => break,
            Some(Input::Line(line)) => line,
            Some(Input::Demand(ticket)) => {
                control.as_mut().unwrap().send(ticket).await?;
                streaming = ticket.is_some();
                deadline.set_after(budget);
                continue;
            }
        };
        if line == "@fleetop:stalled" {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "remote collector stalled",
            ));
        }
        for event in frames.read(line) {
            if matches!(event, Update::Sample(_)) {
                // Subsequent frames can also spend an interval waiting for the next round.
                budget = SAMPLE_INTERVAL + timeout;
                deadline.set_after(budget);
            }
            if !emit(event).await {
                return Ok(());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn sample_updates(data: &str) -> impl Iterator<Item = Update> + '_ {
    let mut frames = frame::Frames::new("lab", "lee");
    data.lines().flat_map(move |line| frames.read(line.into()))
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
    fn delayed_wake_keeps_both_chart_points_without_refreshing_the_sample() {
        let at = |sec| time::OffsetDateTime::from_unix_timestamp(sec).unwrap();
        let mut host = Snapshot::default();
        host.observe(Snapshot {
            last_seen: Some(at(10)),
            ..Default::default()
        });
        let mut cached = Reading {
            deferred: true,
            ..Default::default()
        };
        cached.latest.last_seen = Some(at(9));
        cached.apply(&mut host);
        assert_eq!(host.last_seen, Some(at(9)));
        assert_eq!(host.cpu_history.len(), 2);
        assert!(host.cpu_history[0].at <= host.cpu_history[1].at);
    }

    #[test]
    fn incomplete_frame_expires_even_with_an_open_transport() {
        use futures_lite::AsyncReadExt;
        let partial = b"@fleetop:gpu\n0, T4, 10, 500, 16384\n";
        let output = (&partial[..]).chain(futures_lite::io::repeat(b'\n'));
        let err = block_on(read_frames(
            "lab",
            "lee",
            output,
            async |_| panic!("incomplete frame"),
            None,
            Duration::from_millis(10),
        ))
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert_eq!(failure(&err).message, "Timed out waiting for the server.");
    }

    #[test]
    fn a_stalled_sampler_is_a_retryable_failure_even_while_paused() {
        let (send, demand) = async_channel::bounded(1);
        send.try_send(None).unwrap();
        let mut commands = Vec::new();
        let error = block_on(read_frames(
            "lab",
            "lee",
            &b"@fleetop:stalled\n"[..],
            async |_| panic!("no samples"),
            Some(Control {
                input: &mut commands,
                demand,
            }),
            Duration::from_secs(15),
        ))
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(failure(&error).transient);
    }

    #[test]
    fn silence_has_no_frame_deadline_until_a_viewer_returns() {
        let (send, demand) = async_channel::bounded(1);
        let (output, _open) = piper::pipe(256);
        let mut commands = Vec::new();
        let timeout = Duration::from_millis(20);
        let (error, ()) = block_on(future::zip(
            read_frames(
                "lab",
                "lee",
                output,
                async |_| panic!("no samples"),
                Some(Control {
                    input: &mut commands,
                    demand,
                }),
                timeout,
            ),
            async {
                send.send(None).await.unwrap();
                Timer::after(timeout * 2).await;
                send.send(Some(
                    time::OffsetDateTime::from_unix_timestamp_nanos(42).unwrap(),
                ))
                .await
                .unwrap();
            },
        ));
        assert_eq!(error.unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert_eq!(commands, b"-\n+42\n");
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
            assert_eq!(failure(&io::Error::other(diagnostic)).message, message);
        }
    }
}

#[cfg(test)]
mod history_tests {
    use super::*;
    #[test]
    fn invalid_history_stays_out_of_live_samples_until_ready() {
        for header in [
            "@fleetop:state",
            "@fleetop:history42 1000",
            "@fleetop:history",
            "@fleetop:history 42 -1",
            "@fleetop:history bad 10",
        ] {
            let data = format!(
                "{header}
@fleetop:ready bad
@fleetop:gpu
@fleetop:end
@fleetop:ready 42
@fleetop:gpu
@fleetop:end\n"
            );
            let mut events = Vec::new();
            futures_lite::future::block_on(read_frames(
                "lab",
                "lee",
                data.as_bytes(),
                async |event| {
                    events.push(event);
                    true
                },
                None,
                Duration::from_secs(5),
            ))
            .unwrap();
            assert!(
                matches!(events.as_slice(),
                    [Update::Ready(ticket, None), Update::Sample(_)] if ticket.unix_timestamp_nanos() == 42
                ),
                "{header}"
            );
        }
    }

    #[test]
    fn history_keeps_original_positions_when_inventory_rows_are_rejected() {
        let mut samples = Vec::new();
        for update in sample_updates(
            "@fleetop:history 100000000000 50000
@fleetop:state
@fleetop:gpu
@fleetop:source nvidia
0,T4,-,-,16384,Disabled,GPU-a
0,T4,-,-,16384,Disabled,GPU-b
1,T4,-,-,16384,Disabled,GPU-c
bad,T4,-,-,16384
@fleetop:gpu-status 0
@fleetop:source ascend
0,910,-,-,32768
@fleetop:gpu-status 9
@fleetop:source amd
0,MI300,-,-,65536
@fleetop:gpu-status 0
@fleetop:end
@fleetop:points
20000 50 45,0, 45,0, 12,512, 34,0, 56,0, 78,1024,55,99
30000 75 45,0, 45,0,
@fleetop:state
@fleetop:gpu
@fleetop:source nvidia
0,T4,-,-,16384,Disabled,GPU-a
1,T4,-,-,16384,Disabled,GPU-a
@fleetop:gpu-status 0
@fleetop:end
@fleetop:points
40000 60 10,0, 20,0,
@fleetop:ready 100000000000",
        ) {
            if let Update::History(mut batch) = update {
                batch.visit(|s| samples.push(s.clone()));
            }
        }
        assert_eq!(samples.len(), 2);
        assert_eq!(samples[0].cpu_percent, Some(50));
        assert!(samples[0].inventory_failed());
        let [t4, amd] = samples[0].gpus.as_slice() else {
            panic!()
        };
        assert_eq!(t4.id.physical, "GPU-c");
        assert_eq!(t4.utilization, Some(12));
        assert_eq!(amd.utilization, Some(78));
        assert_eq!(amd.memory.used_mib, Some(1024));
        assert_eq!(amd.power_w, Some(99.));
        assert_eq!(samples[1].cpu_percent, Some(60));
        assert!(samples[1].inventory_failed());
        assert!(samples[1].gpus.is_empty());
    }

    #[test]
    fn wake_reports_masked_history_separately_from_live_samples() {
        let data = b"@fleetop:history 100000000000 50000
@fleetop:state
@fleetop:gpu
@fleetop:source nvidia
0,A100,-,-,100,-,GPU-a
@fleetop:gpu-status 0
@fleetop:process
gpu 0
job 0 1 -
ps 1 lee - -
digest 1 1234567890123456789012345678901234567890123456789012345678901234
@fleetop:end
@fleetop:points
20000 50 0,24,35,42.5
30000 75 0,33,34,43
@fleetop:ready 100000000000\n";
        let mut samples = Vec::new();
        futures_lite::future::block_on(read_frames(
            "lab",
            "lee",
            &data[..],
            async |event| {
                match event {
                    Update::History(mut batch) => batch.visit(|s| samples.push(s.clone())),
                    Update::Ready(_, truncated) => assert!(truncated.is_none()),
                    Update::Sample(_) => panic!("history leaked into live stream"),
                }
                true
            },
            None,
            Duration::from_secs(5),
        ))
        .unwrap();
        assert_eq!(samples.len(), 2);
        assert_eq!(samples[0].last_seen.unwrap().unix_timestamp(), 70);
        assert_eq!(samples[1].cpu_percent, Some(75));
        assert_eq!(samples[0].gpus[0].power_w, Some(42.5));
        assert_eq!(samples[0].gpus[0].allocations[0].user, "lee");
    }
}
