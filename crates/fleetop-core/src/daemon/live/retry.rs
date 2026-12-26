use crate::model::Failure;
use std::{sync::mpsc, time::Instant};

pub(super) struct Retry {
    wake: async_channel::Receiver<()>,
    signal: async_channel::Sender<()>,
    deadline: Option<Instant>,
    reply: Option<mpsc::Sender<Result<(), String>>>,
}

impl Retry {
    pub(super) fn new(failure: &Failure) -> Self {
        let (signal, wake) = async_channel::bounded(1);
        Self {
            wake,
            signal,
            deadline: failure.retry_at,
            reply: None,
        }
    }

    pub(super) fn expedite(&self, failure: &mut Failure) -> bool {
        failure.expedite(Instant::now()) && self.wake.close()
    }

    pub(super) fn reconnect(&self, failure: &mut Failure) -> bool {
        failure.retry_now() && self.wake.close()
    }

    pub(super) fn subscribe(&mut self) -> mpsc::Receiver<Result<(), String>> {
        let (send, recv) = mpsc::channel();
        self.reply = Some(send);
        recv
    }

    pub(super) fn into_reply(self) -> Option<mpsc::Sender<Result<(), String>>> {
        self.reply
    }

    // The collector must release the readings lock while waiting. A request
    // that advances the original deadline also closes the wake channel.
    pub(super) fn wait(&self) -> impl Future<Output = ()> + use<> {
        let signal = self.signal.clone();
        let deadline = self.deadline;
        async move {
            if let Some(at) = deadline {
                futures_lite::future::or(signal.closed(), async {
                    async_io::Timer::at(at).await;
                })
                .await;
            } else {
                signal.closed().await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Snapshot;
    use futures_lite::future::{block_on, poll_once};
    use std::time::Duration;

    #[test]
    fn an_early_query_and_manual_reconnect_share_one_wakeup() {
        let mut host = Snapshot::default();
        host.connection_failed_at(
            "offline".into(),
            true,
            Instant::now() - Duration::from_secs(2),
            None,
        );
        let failure = host.failure.as_mut().unwrap();
        let retry = Retry::new(failure);
        let mut pending = std::pin::pin!(retry.wait());
        assert!(block_on(poll_once(&mut pending)).is_none());
        assert!(retry.expedite(failure));
        assert!(!retry.reconnect(failure));
        assert!(block_on(poll_once(&mut pending)).is_some());
    }

    #[test]
    fn manual_reconnect_wakes_an_exhausted_retry_and_receives_its_result() {
        let mut host = Snapshot::default();
        for _ in 0..3 {
            host.fail("offline".into());
        }
        let failure = host.failure.as_mut().unwrap();
        let mut retry = Retry::new(failure);
        let mut pending = std::pin::pin!(retry.wait());
        assert!(block_on(poll_once(&mut pending)).is_none());
        assert!(retry.reconnect(failure));
        let reply = retry.subscribe();
        assert!(block_on(poll_once(&mut pending)).is_some());
        retry.into_reply().unwrap().send(Ok(())).unwrap();
        assert_eq!(reply.try_recv().unwrap(), Ok(()));
    }
}
