mod gpu;

use crate::{model::Snapshot, ssh};
use async_channel::Sender;
use futures_lite::{AsyncBufReadExt, AsyncRead, StreamExt, io::BufReader};
use std::io;

pub use ssh::discover;

pub async fn run(alias: String, updates: Sender<Snapshot>) -> io::Result<()> {
    let session = ssh::open(&alias, include_str!("monitor/sample.sh")).await?;
    stream(&alias, &session.user, session.output, updates).await
}

async fn stream(
    alias: &str,
    user: &str,
    output: impl AsyncRead + Unpin,
    updates: Sender<Snapshot>,
) -> io::Result<()> {
    let mut lines = BufReader::new(output).lines();
    let mut frame = None;
    let mut section = String::new();
    while let Some(line) = lines.next().await {
        let line = line?;
        match line.as_str() {
            "@fleetop:gpu" => {
                section = line;
                frame = Some(Snapshot {
                    alias: alias.into(),
                    ssh_user: user.into(),
                    ..Default::default()
                })
            }
            "@fleetop:end" => {
                if let Some(snapshot) = frame.take()
                    && updates.send(snapshot).await.is_err()
                {
                    break;
                }
            }
            marker if marker.starts_with("@fleetop:") => section = line,
            _ => {
                if section == "@fleetop:gpu"
                    && let Some(host) = &mut frame
                    && let Some(device) = gpu::device(&line)
                {
                    host.gpus.push(device);
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_lite::future::block_on;

    #[test]
    fn only_device_rows_in_the_gpu_section_count_as_physical_gpus() {
        let output = b"@fleetop:gpu\n0, NVIDIA T4, 12, 500, 16384\n@fleetop:gpu-status 0\n@fleetop:process\n125, lee, 1, 2, 3\n@fleetop:end\n";
        let (tx, rx) = async_channel::bounded(1);
        block_on(stream("eval", "alex", &output[..], tx)).unwrap();
        let host = rx.try_recv().unwrap();
        assert_eq!(host.gpus.len(), 1);
        assert_eq!(host.gpus[0].model, "NVIDIA T4");
    }

    #[test]
    fn successive_frames_replace_physical_readings_and_discard_a_partial_frame() {
        let output = b"login banner
@fleetop:gpu
2, NVIDIA A100, [N/A], 4100, 40960, Enabled
3, NVIDIA L4, 70, 2048, 23034, [N/A]
@fleetop:gpu-status 0
@fleetop:end
@fleetop:gpu
2, NVIDIA A100, 8, [Not Supported], 40960, Disabled
@fleetop:gpu-status 0
@fleetop:end
@fleetop:gpu
2, NVIDIA A100, 99, 45, 40960, Disabled
";
        let (tx, rx) = async_channel::bounded(3);
        block_on(stream("train", "lee", &output[..], tx)).unwrap();
        let first = rx.try_recv().unwrap();
        assert_eq!(first.alias, "train");
        assert_eq!(first.ssh_user, "lee");
        assert_eq!(first.gpus.len(), 2);
        let gpu = &first.gpus[0];
        assert_eq!(gpu.index, 2);
        assert_eq!(gpu.model, "NVIDIA A100");
        assert!(gpu.mig_enabled);
        assert_eq!(gpu.utilization, None);
        assert_eq!(gpu.memory.used_mib, Some(4100));
        assert_eq!(gpu.memory.total_mib, Some(40960));
        let next = rx.try_recv().unwrap();
        assert_eq!(next.gpus.len(), 1);
        assert_eq!(next.gpus[0].utilization, Some(8));
        assert!(!next.gpus[0].mig_enabled);
        assert_eq!(next.gpus[0].memory.used_mib, None);
        assert!(rx.try_recv().is_err());
    }
}
