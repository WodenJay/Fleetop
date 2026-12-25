use super::{Arc, Component, Duration, Instant, Mutex};

#[derive(Default)]
pub(super) struct Clients {
    pub(super) count: usize,
    watches: usize,
    dashboards: usize,
    pub(super) reserved: bool,
    quiet_since: Option<Instant>,
}

impl Clients {
    pub(super) fn connect(&mut self) -> bool {
        if self.reserved {
            return false;
        }
        self.count += 1;
        true
    }

    pub(super) fn disconnect(&mut self, now: Instant) {
        self.count -= 1;
        self.quiet_since = Some(now);
    }

    pub(super) fn staged(&mut self, now: Instant) {
        self.quiet_since = Some(now);
    }

    // At final authorization the installer itself owns one connection.
    pub(super) fn ready(
        &self,
        component: Component,
        requested: bool,
        installer: usize,
        now: Instant,
    ) -> bool {
        if requested {
            let dashboards = if component == Component::Cli {
                self.dashboards
            } else {
                0
            };
            return self.count == installer + self.watches + dashboards;
        }
        self.count == installer
            && self
                .quiet_since
                .is_some_and(|since| now.duration_since(since) >= Duration::from_secs(300))
    }
}

pub(crate) struct Activity {
    clients: Arc<Mutex<Clients>>,
    stream: Option<Component>,
}

impl Activity {
    pub(super) fn connect(clients: &Arc<Mutex<Clients>>) -> Option<Self> {
        clients.lock().unwrap().connect().then(|| Self {
            clients: clients.clone(),
            stream: None,
        })
    }

    pub(crate) fn streaming(&mut self, stream: Option<Component>) {
        if self.stream == stream {
            return;
        }
        let mut clients = self.clients.lock().unwrap();
        match self.stream {
            Some(Component::Cli) => clients.watches -= 1,
            Some(Component::Gui) => clients.dashboards -= 1,
            None => (),
        }
        match stream {
            Some(Component::Cli) => clients.watches += 1,
            Some(Component::Gui) => clients.dashboards += 1,
            None => (),
        }
        self.stream = stream;
    }
}

impl Drop for Activity {
    fn drop(&mut self) {
        self.streaming(None);
        self.clients.lock().unwrap().disconnect(Instant::now());
    }
}
