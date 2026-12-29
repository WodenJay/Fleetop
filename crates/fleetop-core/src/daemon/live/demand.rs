use super::{Document, Live, Readings, Settings, Snapshot, monitor};
use std::sync::Arc;
use time::OffsetDateTime;

pub(super) struct Stream {
    recording: super::recording::Recording,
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
    fn request(&mut self, active: bool, now: OffsetDateTime) {
        // A superseded wake cannot make an earlier in-flight reading newer.
        let paused_at = self.cutoff().unwrap_or(now);
        self.state = if active {
            State::Waking {
                ticket: now,
                paused_at,
            }
        } else {
            State::Paused(paused_at)
        };
        let _ = self.control.force_send(active.then_some(now));
    }

    pub(super) fn configure(&mut self, alias: &str, settings: &Settings) {
        self.recording.configure(alias, settings);
    }

    pub(super) fn history(&mut self, batch: &mut monitor::history::History) {
        self.recording.history(batch);
    }

    fn ready(&mut self, ticket: OffsetDateTime, truncated: Option<crate::stats::Range>) -> bool {
        // Even a superseded wake closes its archive before the next sample arrives.
        self.recording.ready(truncated);
        if !matches!(self.state, State::Waking { ticket: expected, .. } if expected == ticket) {
            return false;
        }
        self.state = State::Streaming;
        true
    }

    // Only live readings advance an alert. An ordinary frame received before
    // the matching acknowledgement may still belong to the previous viewer.
    pub(super) fn apply(
        &mut self,
        mut sample: monitor::Reading,
        host: &mut Snapshot,
        settings: &Settings,
    ) -> bool {
        self.recording.sample(&sample.latest, sample.deferred);
        if let Some(rules) = settings.ignored.get(&host.alias) {
            sample.latest.apply_rules(rules);
        }
        sample.latest.destination = host.destination;
        let cutoff = self.cutoff();
        if !sample.deferred
            && let Some(at) = cutoff
        {
            sample.latest.last_seen = sample.latest.last_seen.min(Some(at));
        }
        let live = !sample.deferred && cutoff.is_none();
        sample.apply(host);
        settings.monitoring().restrict(host);
        live
    }

    fn cutoff(&self) -> Option<OffsetDateTime> {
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
            .any(|a| a.watches(alias, &document.settings))
}

impl Readings {
    pub(super) fn open_stream(&mut self, alias: &str) -> crate::monitor::Demand {
        let (control, demand) = async_channel::bounded(1);
        let mut stream = Stream {
            recording: super::recording::Recording::new(
                alias,
                &self.document.settings,
                &self.traffic,
            ),
            control,
            state: State::Streaming,
        };
        stream.request(
            needed(&self.document, self.clients, alias),
            OffsetDateTime::now_utc(),
        );
        self.streams.insert(alias.into(), stream);
        demand
    }

    pub(super) fn refresh_streams(&mut self) {
        // The last queued frame still needs its cutoff after SSH closes.
        for (alias, stream) in &mut self.streams {
            let active = needed(&self.document, self.clients, alias);
            let was_active = !matches!(stream.state, State::Paused(_));
            if active != was_active {
                stream.request(active, OffsetDateTime::now_utc());
            }
        }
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

    pub(in crate::daemon) fn sync_stats(&self) -> Vec<String> {
        let (readings, _) = self
            .changed
            .wait_timeout_while(
                self.readings.lock().unwrap(),
                std::time::Duration::from_millis(1500),
                |r| {
                    r.streams
                        .keys()
                        .any(|alias| r.connected(alias) && r.waking(alias))
                },
            )
            .unwrap();
        readings
            .streams
            .keys()
            .filter(|alias| readings.connected(alias) && readings.waking(alias))
            .cloned()
            .collect()
    }

    pub(super) fn ready(
        &self,
        alias: &str,
        ticket: OffsetDateTime,
        truncated: Option<crate::stats::Range>,
    ) {
        let mut r = self.readings.lock().unwrap();
        if r.streams
            .get_mut(alias)
            .is_some_and(|stream| stream.ready(ticket, truncated))
        {
            // Acknowledge sync waiters without publishing a second dashboard
            // frame: readiness by itself is not a new observation.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wake_acknowledgement_completes_sync_without_publishing_a_dashboard_frame() {
        let home = crate::support::Home::new();
        let (file, fields) =
            crate::settings::SettingsFile::open(&home.path().join("layout.json")).unwrap();
        let live = Live::start(
            Default::default(),
            file,
            Document::open(fields).unwrap(),
            Default::default(),
        );
        let _viewer = live.viewing();
        let demand = live.readings.lock().unwrap().open_stream("train");
        let ticket = demand.try_recv().unwrap().unwrap();
        let (revision, _) = live.dashboard(None);
        std::thread::scope(|scope| {
            // Hold the lock until the waiter is registered so the wake cannot race ahead.
            let mut readings = live.readings.lock().unwrap();
            scope.spawn(|| live.ready("train", ticket, None));
            while readings.waking("train") {
                let (next, timeout) = live
                    .changed
                    .wait_timeout(readings, std::time::Duration::from_secs(5))
                    .unwrap();
                assert!(!timeout.timed_out(), "sync waiter was not notified");
                readings = next;
            }
        });
        assert!(live.sync_stats().is_empty());
        assert_eq!(live.dashboard(None).0, revision);
    }

    #[test]
    fn superseded_wake_records_history_before_the_deferred_sample() {
        use crate::{stats, transport::Traffic};
        use monitor::Update;
        let home = crate::support::Home::new();
        let path = home.path().join("statistics.sqlite");
        let settings = Settings::default();
        let (control, _demand) = async_channel::bounded(1);
        let mut stream = Stream {
            recording: super::super::recording::Recording::new(
                "lab",
                &settings,
                &Traffic::test(&path),
            ),
            control,
            state: State::Streaming,
        };
        let at = |sec| OffsetDateTime::from_unix_timestamp(sec).unwrap();
        stream.request(false, at(1));
        stream.request(true, at(31));
        stream.request(false, at(32));
        stream.request(true, at(33));

        let mut host = Snapshot::default();
        for event in monitor::sample_updates(
            "@fleetop:deferred 31000000000 1000
@fleetop:gpu
@fleetop:end
@fleetop:history 31000000000 31000
@fleetop:state
@fleetop:gpu
@fleetop:end
@fleetop:points
10000 20
20000 30
@fleetop:ready 31000000000",
        ) {
            match event {
                Update::Sample(sample) => assert!(!stream.apply(*sample, &mut host, &settings)),
                Update::History(mut batch) => stream.history(&mut batch),
                Update::Ready(ticket, gap) => assert!(!stream.ready(ticket, gap)),
            }
        }
        assert_eq!(host.last_seen, Some(at(30)));
        let store = stats::Store::open(&path).unwrap();
        let observed = || {
            store
                .report(
                    &stats::Query {
                        view: stats::View::Monitoring,
                        period: stats::Period::All,
                        ..Default::default()
                    },
                    40,
                    &[],
                )
                .unwrap()
                .totals
                .observed_seconds
        };
        assert_eq!(observed(), 20);
        assert!(stream.ready(at(33), None));
        let mut live = monitor::Reading::default();
        live.latest.last_seen = Some(at(40));
        assert!(stream.apply(live, &mut host, &settings));
        assert_eq!(observed(), 30);
    }

    #[test]
    fn only_the_current_wake_can_release_live_evidence() {
        let (control, _demand) = async_channel::bounded(1);
        let mut stream = Stream {
            recording: super::super::recording::Recording::new(
                "lab",
                &Default::default(),
                &Default::default(),
            ),
            control,
            state: State::Streaming,
        };
        let at = |sec| OffsetDateTime::from_unix_timestamp(sec).unwrap();
        stream.request(false, at(1));
        stream.request(true, at(2));
        stream.request(false, at(3));
        stream.request(true, at(4));
        assert!(!stream.ready(at(2), None));

        let settings = Settings::default();
        let mut host = Snapshot::default();
        let reading = |sec, deferred| {
            let mut sample = monitor::Reading::default();
            sample.latest.last_seen = Some(at(sec));
            sample.deferred = deferred;
            sample
        };
        assert!(!stream.apply(reading(5, false), &mut host, &settings));
        assert_eq!(host.last_seen, Some(at(1)));
        assert!(stream.ready(at(4), None));
        assert!(!stream.apply(reading(3, true), &mut host, &settings));
        assert_eq!(host.last_seen, Some(at(3)));
        assert!(stream.apply(reading(6, false), &mut host, &settings));
        assert_eq!(host.last_seen, Some(at(6)));
    }
}
