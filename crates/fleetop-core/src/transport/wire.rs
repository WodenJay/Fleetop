use super::traffic::Metered;
use async_compression::{
    Level,
    futures::bufread::{GzipEncoder, XzDecoder},
};
use futures_lite::{
    AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, io::BufReader,
};
use std::io;

// Probe both directions before accepting any script bytes. Older xz versions
// lack timed flushing and would buffer several samples on a quiet server.
pub(super) const COMMAND: &str = concat!(
    "sh -c 'unset GZIP XZ_OPT XZ_DEFAULTS; ",
    "compress() { xz -T1 -1 --flush-timeout=60 -c; }; ",
    "if { gzip -c </dev/null | gzip -dc && compress </dev/null; } >/dev/null 2>&1; ",
    // Read exactly the upload, leaving stdin attached for stream control.
    r#"then printf "\n@fleetop:xz\n"; read -r n && script=$(head -c "$n" | gzip -dc) && sh -c "$script" | compress; "#,
    r#"else printf "\n@fleetop:plain\n"; read -r n && script=$(head -c "$n") && exec sh -c "$script"; fi'"#,
);

pub(super) type Output = Box<dyn AsyncRead + Unpin + Send>;

pub(super) async fn start(
    input: &mut Metered<impl AsyncWrite + Unpin>,
    output: impl AsyncRead + Unpin + Send + 'static,
    script: &str,
) -> io::Result<Output> {
    let mut output = BufReader::new(output);
    // Login scripts may print a banner before the shell announces its mode.
    let mut greeting = (&mut output).take(64 * 1024);
    let mut line = Vec::new();
    let compressed = loop {
        if greeting.limit() == 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        line.clear();
        if greeting.read_until(b'\n', &mut line).await? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        match line.as_slice() {
            b"@fleetop:xz\n" => break true,
            b"@fleetop:plain\n" => break false,
            _ => continue,
        }
    };
    // The greeting confirms that SSH delivered the command outside stdin.
    input.traffic.upload(COMMAND.len());
    let script = script.replace("\r\n", "\n");
    let mut gzip = Vec::new();
    let upload = if compressed {
        GzipEncoder::with_quality(script.as_bytes(), Level::Best)
            .read_to_end(&mut gzip)
            .await?;
        gzip.as_slice()
    } else {
        script.as_bytes()
    };
    input
        .write_all(format!("{}\n", upload.len()).as_bytes())
        .await?;
    input.write_all(upload).await?;
    input.flush().await?;
    let stream: Output = if compressed {
        // Preset 1 needs a 1 MiB dictionary plus decoder state.
        Box::new(XzDecoder::with_mem_limit(output, 2 * 1024 * 1024))
    } else {
        Box::new(output)
    };
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::Traffic;
    use futures_lite::{AsyncReadExt, future::block_on};

    #[test]
    fn traffic_counts_compressed_upload_download_and_stream_controls() {
        use async_compression::futures::bufread::XzEncoder;

        block_on(async {
            let home = crate::support::Home::new();
            let path = home.path().join("usage");
            let traffic = Traffic::test(&path);
            let sample = "@fleetop:end\n".repeat(4096);
            let mut response = b"@fleetop:xz\n".to_vec();
            XzEncoder::with_quality(sample.as_bytes(), Level::Precise(1))
                .read_to_end(&mut response)
                .await
                .unwrap();
            let received = response.len();
            let mut sent = Vec::new();
            let mut input = traffic.meter(&mut sent);
            let output = traffic.meter(futures_lite::io::Cursor::new(response));
            let mut stream = start(&mut input, output, &sample).await.unwrap();
            input.write_all(b"-\n").await.unwrap();
            let mut decoded = String::new();
            stream.read_to_string(&mut decoded).await.unwrap();
            assert_eq!(decoded, sample);
            let expected = (COMMAND.len() + sent.len() + received) as u64;
            let report = crate::stats::Store::open(&path)
                .unwrap()
                .report(
                    &crate::stats::Query {
                        view: crate::stats::View::Monitoring,
                        period: crate::stats::Period::All,
                        ..Default::default()
                    },
                    crate::stats::now(),
                    &[],
                )
                .unwrap();
            assert_eq!(report.lifetime_bytes, expected);
            assert_eq!(report.totals.download, received as u64);
        });
    }

    #[test]
    fn compressed_sessions_deliver_each_flush_before_and_after_reconnect() {
        use async_compression::futures::{bufread::GzipDecoder, write::XzEncoder};

        for session in 1..=2 {
            block_on(crate::transport::connecting(async {
                let (output, mut server) = piper::pipe(8192);
                server.write_all(b"@fleetop:xz\n").await?;
                let mut upload = Vec::new();
                let mut stream = start(
                    &mut Traffic::default().meter(&mut upload),
                    output,
                    "sample\r\n",
                )
                .await?;
                let mut script = String::new();
                let (length, data) = upload.split_once(|&b| b == b'\n').unwrap();
                assert_eq!(length, data.len().to_string().as_bytes());
                GzipDecoder::new(data).read_to_string(&mut script).await?;
                assert_eq!(script, "sample\n");

                let mut encoder = XzEncoder::with_quality(server, Level::Precise(1));
                encoder.write_all(b"@fleetop:ready 1\n").await?;
                encoder.flush().await?;
                let mut ready = [0; 17];
                stream.read_exact(&mut ready).await?;
                assert_eq!(&ready, b"@fleetop:ready 1\n");
                for tick in 1..=2 {
                    let frame = format!("task 42 lee {session} {tick} 20 training\n").repeat(4096);
                    encoder.write_all(frame.as_bytes()).await?;
                    encoder.flush().await?;
                    let mut decoded = vec![0; frame.len()];
                    stream.read_exact(&mut decoded).await?;
                    assert!(decoded == frame.as_bytes());
                }
                drop(encoder);
                let err = stream.read(&mut [0]).await.unwrap_err();
                let failure = crate::monitor::failure(&err);
                assert_eq!(failure.message, "Connection closed.");
                assert!(failure.transient);
                Ok(())
            }))
            .unwrap();
        }
    }

    #[test]
    fn oversized_banner_rejects_the_handshake_before_upload() {
        let mut upload = Vec::new();
        let invalid = futures_lite::io::repeat(b'x');
        let Err(error) = block_on(start(
            &mut Traffic::default().meter(&mut upload),
            invalid,
            "sample\n",
        )) else {
            panic!("unexpected handshake success");
        };
        assert!(upload.is_empty());
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn ssh_warning_cannot_mask_a_corrupt_compressed_stream() {
        let warning = b"Warning: connection uses a legacy algorithm\n";
        let error = block_on(crate::transport::with_diagnostics(&warning[..], async {
            let response = b"@fleetop:xz\n@fleetop:gpu\n@fleetop:end\n";
            let mut stream = start(
                &mut Traffic::default().meter(Vec::new()),
                &response[..],
                "sample\n",
            )
            .await?;
            stream.read(&mut [0; 256]).await?;
            Ok(())
        }))
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(!crate::monitor::failure(&error).transient);
    }

    #[test]
    #[cfg_attr(not(target_os = "linux"), ignore = "requires awk on PATH")]
    fn full_archive_reports_the_dropped_interval_and_recovers_on_next_pause() {
        use std::{io::Write, process::Stdio};
        // Drive the real gate with a deterministic clock and interleaved controls.
        let gate = include_str!("../monitor/collector/stream.sh");
        let (_, body) = gate.split_once("function uptime(").unwrap();
        let (_, body) = body.split_once("\n}").unwrap();
        let program = format!(
            "function uptime() {{ return clock_ms += 10000 }}\n{}",
            body.trim_end().trim_end_matches('\'')
        );
        let mut child = crate::support::command("awk")
            .arg(program)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let frame = "@fleetop:gpu\n@fleetop:end\n";
        let oversized = "x".repeat(2 * 1024 * 1024);
        write!(child.stdin.take().unwrap(),
            "\x01-\n{frame}@fleetop:gpu\n{oversized}\n@fleetop:end\n{frame}\x01+1\n\x01-\n{frame}{frame}\x01+2\n"
        ).unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        let frames = String::from_utf8(output.stdout).unwrap();
        let (first, second) = frames.split_once("@fleetop:ready 1").unwrap();
        assert!(first.contains("@fleetop:points\n10000 "));
        assert!(first.contains("@fleetop:truncated 10000 30000"));
        assert!(second.contains("@fleetop:points\n50000 "));
        assert!(!second.contains("@fleetop:truncated"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn wake_mid_round_flushes_only_the_last_complete_sample_once() {
        use std::process::Stdio;
        let script = concat!(
            r#"sample() {
    for name in old latest; do
        printf '@fleetop:gpu\n@fleetop:system\nmodel %s\n@fleetop:end\n' "$name"
    done
    printf '@fleetop:gpu\n@fleetop:system\nmodel part'
    echo collected >&2
}
"#,
            include_str!("../monitor/collector/stream.sh"),
        );
        for command in [COMMAND.to_owned(), COMMAND.replace("if {", "if false && {")] {
            block_on(crate::transport::connecting(async {
                let mut child = async_process::Command::new("/bin/sh")
                    .args(["-c", &command])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .kill_on_drop(true)
                    .spawn()?;
                let mut input = Traffic::default().meter(child.stdin.take().unwrap());
                let output = start(&mut input, child.stdout.take().unwrap(), script).await?;
                input.write_all(b"-\n").await?;
                let mut signal = String::new();
                BufReader::new(child.stderr.take().unwrap())
                    .read_line(&mut signal)
                    .await?;
                assert_eq!(signal, "collected\n");
                input.write_all(b"+1798217398765432100\n-\n+2\n").await?;
                let mut frames = String::new();
                let mut reader = BufReader::new(output);
                while !frames.ends_with("@fleetop:ready 2\n") {
                    assert_ne!(reader.read_line(&mut frames).await?, 0);
                }
                assert!(frames.contains("@fleetop:trend 1798217398765432100 "));
                assert!(frames.contains("@fleetop:deferred 1798217398765432100 "));
                assert_eq!(frames.matches("model ").count(), 1);
                assert!(frames.contains("model latest\n"));
                assert_eq!(frames.matches("@fleetop:history ").count(), 1);
                assert!(
                    frames.find("model latest").unwrap() < frames.find("@fleetop:history").unwrap()
                );
                drop(input);
                assert!(child.status().await?.success());
                Ok(())
            }))
            .unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn missing_tools_or_unsupported_xz_options_run_the_plain_script_once() {
        use std::os::unix::fs::symlink;

        let dir = crate::support::Home::new();
        symlink("/bin/sh", dir.path().join("sh")).unwrap();
        symlink("/usr/bin/head", dir.path().join("head")).unwrap();
        let run = || {
            let output = crate::support::command("/bin/sh")
                .env("PATH", dir.path())
                .args(["-c", &format!("{COMMAND} <<EOF\n12\necho sample\nEOF")])
                .output()
                .unwrap();
            assert!(output.status.success());
            assert_eq!(output.stdout, b"\n@fleetop:plain\nsample\n");
            assert!(output.stderr.is_empty());
        };
        run();
        symlink("/usr/bin/gzip", dir.path().join("gzip")).unwrap();
        symlink("/usr/bin/false", dir.path().join("xz")).unwrap();
        run();
    }

    #[test]
    fn plain_server_gets_lf_script_and_preserves_first_sample_after_banner() {
        block_on(async {
            let mut upload = Vec::new();
            let response = b"welcome\n@fleetop:plain\n@fleetop:gpu\n@fleetop:end\n";
            let mut stream = start(
                &mut Traffic::default().meter(&mut upload),
                &response[..],
                "sample\r\n",
            )
            .await
            .unwrap();
            upload.extend_from_slice(b"+1\n");
            assert_eq!(upload, b"7\nsample\n+1\n");
            let mut frame = String::new();
            stream.read_to_string(&mut frame).await.unwrap();
            assert_eq!(frame, "@fleetop:gpu\n@fleetop:end\n");
        });
    }
}
