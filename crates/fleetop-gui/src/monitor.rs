use crate::model::Snapshot;
use async_channel::Sender;
pub use fleetop_core::monitor::failure_message;
use fleetop_core::monitor::stream;
use std::io;

pub async fn run(alias: String, updates: Sender<Snapshot>) -> io::Result<()> {
    if let Some(root) = crate::UI_SMOKE.get() {
        let sample = std::fs::read(root.join(format!("{alias}.sample")))?;
        stream(&alias, "lee", sample.as_slice(), updates.clone()).await?;
        // Keep the fixture connected until the UI drops its receiver.
        updates.closed().await;
        return Ok(());
    }
    fleetop_core::monitor::run(alias, updates).await
}

#[cfg(test)]
pub(crate) fn sample_frame(output: &[u8]) -> Snapshot {
    let (tx, rx) = async_channel::unbounded();
    futures_lite::future::block_on(stream("train", "lee", output, tx)).unwrap();
    rx.try_recv().unwrap()
}
