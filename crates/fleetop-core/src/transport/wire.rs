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
    r#"then printf "\n@fleetop:xz\n"; gzip -dc | sh -s | compress; "#,
    r#"else printf "\n@fleetop:plain\n"; exec sh -s; fi'"#,
);

pub(super) type Output = Box<dyn AsyncRead + Unpin + Send>;

pub(super) async fn start(
    mut input: impl AsyncWrite + Unpin,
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
    let script = script.replace("\r\n", "\n");
    let stream: Output = if compressed {
        let upload = GzipEncoder::with_quality(script.as_bytes(), Level::Best);
        futures_lite::io::copy(upload, &mut input).await?;
        // Preset 1 needs a 1 MiB dictionary plus decoder state.
        Box::new(XzDecoder::with_mem_limit(output, 2 * 1024 * 1024))
    } else {
        input.write_all(script.as_bytes()).await?;
        Box::new(output)
    };
    input.close().await?;
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_lite::{AsyncReadExt, future::block_on};

    #[test]
    fn compressed_sessions_deliver_each_flush_before_and_after_reconnect() {
        use async_compression::futures::{bufread::GzipDecoder, write::XzEncoder};

        for session in 1..=2 {
            block_on(crate::transport::connecting(async {
                let (output, mut server) = piper::pipe(8192);
                server.write_all(b"@fleetop:xz\n").await?;
                let mut upload = Vec::new();
                let mut stream = start(&mut upload, output, "sample\r\n").await?;
                let mut script = String::new();
                GzipDecoder::new(upload.as_slice())
                    .read_to_string(&mut script)
                    .await?;
                assert_eq!(script, "sample\n");

                let mut encoder = XzEncoder::with_quality(server, Level::Precise(1));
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
                assert_eq!(crate::monitor::failure(&err), ("Connection closed.", true));
                Ok(())
            }))
            .unwrap();
        }
    }

    #[test]
    fn oversized_banner_rejects_the_handshake_before_upload() {
        let mut upload = Vec::new();
        let invalid = futures_lite::io::repeat(b'x');
        let Err(error) = block_on(start(&mut upload, invalid, "sample\n")) else {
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
            let mut stream = start(Vec::new(), &response[..], "sample\n").await?;
            stream.read(&mut [0; 256]).await?;
            Ok(())
        }))
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(!crate::monitor::failure(&error).1);
    }

    #[cfg(unix)]
    #[test]
    fn missing_tools_or_unsupported_xz_options_run_the_plain_script_once() {
        use std::os::unix::fs::symlink;

        let dir = crate::support::Home::new();
        symlink("/bin/sh", dir.path().join("sh")).unwrap();
        let run = || {
            let output = crate::support::command("/bin/sh")
                .env("PATH", dir.path())
                .args(["-c", &format!("{COMMAND} <<EOF\necho sample\nEOF")])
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
            let mut stream = start(&mut upload, &response[..], "sample\r\n")
                .await
                .unwrap();
            assert_eq!(upload, b"sample\n");
            let mut frame = String::new();
            stream.read_to_string(&mut frame).await.unwrap();
            assert_eq!(frame, "@fleetop:gpu\n@fleetop:end\n");
        });
    }
}
