use super::{Live, Readings};
use std::sync::Arc;
use time::OffsetDateTime;

// One ticket per resume. A late acknowledgement must not release a query
// that arrived after another pause, even when both use the same SSH session.
pub(super) struct Stream {
    control: async_channel::Sender<Option<i128>>,
    active: bool,
    pending: Option<i128>,
}

impl Readings {
    pub(super) fn open_stream(&mut self, alias: &str) -> async_channel::Receiver<Option<i128>> {
        let (control, demand) = async_channel::bounded(1);
        control.try_send(None).unwrap();
        self.streams.insert(
            alias.into(),
            Stream {
                control,
                active: false,
                pending: None,
            },
        );
        self.refresh_streams();
        demand
    }

    pub(super) fn refresh_streams(&mut self) {
        let all = self.clients > 0 || !self.document.settings.lazy_stream;
        let layout = &self.document.settings.organization;
        self.streams.retain(|alias, stream| {
            let needed = all
                || self
                    .document
                    .alerts
                    .iter()
                    .any(|a| a.watches(alias, layout));
            if needed != stream.active {
                stream.active = needed;
                stream.pending = needed.then(|| OffsetDateTime::now_utc().unix_timestamp_nanos());
                let _ = stream.control.force_send(stream.pending);
            }
            !stream.control.is_closed()
        });
    }

    // A completed SSH handshake, not the presence of a local sample, proves
    // the connection is open when the collector starts in silent mode.
    pub(super) fn connected(&self, alias: &str) -> bool {
        self.streams
            .get(alias)
            .is_some_and(|s| !s.control.is_closed())
    }

    pub(super) fn waking(&self, alias: &str) -> bool {
        self.streams.get(alias).is_some_and(|s| s.pending.is_some())
    }
}

pub(crate) struct Viewer(Arc<Live>);

impl Live {
    pub(in crate::daemon) fn viewing(self: &Arc<Self>) -> Viewer {
        let mut r = self.readings.lock().unwrap();
        r.clients += 1;
        if r.clients == 1 {
            r.refresh_streams();
        }
        Viewer(self.clone())
    }

    pub(super) fn ready(&self, alias: &str, ticket: i128) {
        let mut r = self.readings.lock().unwrap();
        if let Some(stream) = r.streams.get_mut(alias)
            && stream.pending == Some(ticket)
        {
            stream.pending = None;
            self.changed.notify_all();
        }
    }
}

impl Drop for Viewer {
    fn drop(&mut self) {
        let mut r = self.0.readings.lock().unwrap();
        r.clients -= 1;
        if r.clients == 0 {
            r.refresh_streams();
        }
    }
}
