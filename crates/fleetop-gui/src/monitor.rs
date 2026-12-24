use crate::model::Snapshot;
use fleetop_core::monitor::stream;

pub(crate) fn sample_frame(output: &[u8]) -> Snapshot {
    let (tx, rx) = async_channel::unbounded();
    futures_lite::future::block_on(stream("train", "lee", output, tx)).unwrap();
    rx.try_recv().unwrap()
}
