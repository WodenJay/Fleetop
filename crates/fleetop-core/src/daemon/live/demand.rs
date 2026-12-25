use super::{Document, Live, Readings};
use std::sync::Arc;
use time::OffsetDateTime;

pub(super) struct Stream {
    control: async_channel::Sender<Option<OffsetDateTime>>,
    state: State,
}

enum State {
    Paused(OffsetDateTime),
    Waking {
        ticket: OffsetDateTime,
        paused_at: OffsetDateTime,
    },
    Streaming,
}

impl Stream {
    fn request(&mut self, active: bool) {
        let now = OffsetDateTime::now_utc();
        self.state = if active {
            State::Waking {
                ticket: now,
                paused_at: self.cutoff().unwrap_or(now),
            }
        } else {
            State::Paused(now)
        };
        let _ = self.control.force_send(active.then_some(now));
    }

    // Until the matching acknowledgement, even an ordinary frame can be
    // left over from the previous viewer. It cannot prove freshness.
    pub(super) fn cutoff(&self) -> Option<OffsetDateTime> {
        match self.state {
            State::Paused(at) => Some(at),
            State::Waking { paused_at, .. } => Some(paused_at),
            State::Streaming => None,
        }
    }
}

fn needed(document: &Document, clients: usize, alias: &str) -> bool {
    clients > 0
        || !document.settings.lazy_stream()
        || document
            .alerts
            .iter()
            .any(|a| a.watches(alias, &document.settings.organization))
}

impl Readings {
    pub(super) fn open_stream(&mut self, alias: &str) -> crate::monitor::Demand {
        let (control, demand) = async_channel::bounded(1);
        let mut stream = Stream {
            control,
            state: State::Streaming,
        };
        stream.request(needed(&self.document, self.clients, alias));
        self.streams.insert(alias.into(), stream);
        demand
    }

    pub(super) fn refresh_streams(&mut self) {
        self.streams.retain(|alias, stream| {
            let active = needed(&self.document, self.clients, alias);
            let was_active = !matches!(stream.state, State::Paused(_));
            if active != was_active {
                stream.request(active);
            }
            !stream.control.is_closed()
        });
    }

    // A successful SSH handshake, not a local sample, establishes connectivity.
    pub(super) fn connected(&self, alias: &str) -> bool {
        self.streams
            .get(alias)
            .is_some_and(|s| !s.control.is_closed())
    }

    pub(super) fn waking(&self, alias: &str) -> bool {
        self.streams
            .get(alias)
            .is_some_and(|s| matches!(s.state, State::Waking { .. }))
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

    pub(super) fn ready(&self, alias: &str, ticket: OffsetDateTime) {
        let mut r = self.readings.lock().unwrap();
        if let Some(stream) = r.streams.get_mut(alias)
            && matches!(stream.state, State::Waking { ticket: expected, .. } if expected == ticket)
        {
            stream.state = State::Streaming;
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
