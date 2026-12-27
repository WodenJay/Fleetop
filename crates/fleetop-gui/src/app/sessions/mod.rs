use super::Fleetop;
use crate::{
    model::Snapshot,
    settings::{Layout, Section, report},
};
use fleetop_core::daemon::{Alert, Client, NetworkUsage};
use gpui_kit::Context;

#[derive(Default)]
pub(crate) struct Sessions {
    run_id: Option<u64>,
    sections: Vec<Section>,
    pub(crate) alerts: Vec<Alert>,
    pub(crate) network_usage: Option<NetworkUsage>,
    pub(crate) error: Option<String>,
}

impl Sessions {
    pub fn connected(&self) -> bool {
        self.run_id.is_some()
    }

    pub(crate) fn sections(&self) -> &[Section] {
        &self.sections
    }

    pub(crate) fn hosts(&self) -> impl Iterator<Item = &Snapshot> {
        self.sections.iter().flat_map(|s| &s.hosts)
    }

    pub(crate) fn alert_armed(&self, alias: &str) -> bool {
        self.alerts.iter().any(|alert| alert.armed(alias))
    }

    pub(super) fn regroup(&mut self, layout: &mut Layout) {
        let hosts = self
            .sections
            .drain(..)
            .flat_map(|s| s.hosts)
            .filter(|host| !layout.hidden.contains(&host.alias))
            .collect();
        self.sections = layout.regroup(hosts);
    }

    pub(crate) fn can_retry_any(&self) -> bool {
        self.hosts()
            .any(|h| h.failure.as_ref().is_some_and(|f| f.can_retry_now()))
    }
}

#[derive(Default)]
pub(crate) struct Opening {
    pub layout: Layout,
    pub(super) attached: bool,
    pub(super) frames:
        Option<async_channel::Receiver<std::io::Result<fleetop_core::daemon::Dashboard>>>,
}

impl Opening {
    pub fn start(mut layout: Layout) -> Self {
        let attached = layout.attach();
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let run = || -> std::io::Result<()> {
                if !attached {
                    return Client::check_compatibility();
                }
                // CI owns a foreground resident. Never start a detached replacement.
                let mut ready = crate::UI_SMOKE.get().filter(|_| crate::ci_smoke());
                let mut client = if let Some(root) = ready {
                    loop {
                        if let Some(client) = Client::connect_isolated(root)? {
                            break client;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(50));
                    }
                } else {
                    Client::start()?
                };
                let mut feed = client.dashboard();
                while !tx.is_closed() {
                    let frame = feed.next_frame()?;
                    if let Some(root) = ready.take() {
                        std::fs::write(root.join("dashboard.ready"), b"")?;
                    }
                    if tx.send_blocking(Ok(frame)).is_err() {
                        break;
                    }
                }
                Ok(())
            };
            if let Err(error) = run() {
                let _ = tx.send_blocking(Err(error));
            }
        });
        Self {
            layout,
            attached,
            frames: Some(rx),
        }
    }
}

impl Fleetop {
    pub(super) fn subscribe(
        rx: async_channel::Receiver<std::io::Result<fleetop_core::daemon::Dashboard>>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            while let Ok(result) = rx.recv().await {
                if this
                    .update(cx, |app, cx| {
                        if let Err(error) = &result
                            && let Some(version) = fleetop_core::daemon::incompatible(error)
                        {
                            app.require_update(version, cx);
                            return;
                        }
                        match result {
                            Ok(frame) => {
                                if app.sessions.run_id != Some(frame.run_id) {
                                    app.sessions.run_id = Some(frame.run_id);
                                    app.layout.reset_revision();
                                    app.sync_hotkey();
                                    app.peek.connect();
                                    for alias in &app.aliases {
                                        app.motion.invalidate(alias);
                                    }
                                }
                                for alias in &frame.aliases {
                                    if app.layout.ignored(alias)
                                        != frame
                                            .settings
                                            .ignored
                                            .get(alias)
                                            .map_or(&[][..], Vec::as_slice)
                                    {
                                        app.motion.invalidate(alias);
                                    }
                                }
                                if !app.layout.accept(frame.settings_revision, frame.settings) {
                                    return;
                                }
                                app.aliases = frame.aliases;
                                app.motion.retain_visible(&app.layout);
                                app.selection.retain_visible(&app.layout);
                                app.sessions.alerts = frame.alerts;
                                app.sessions.network_usage = frame.network_usage;
                                app.sessions.sections = app.layout.regroup(frame.hosts);
                            }
                            Err(error) if error.kind() == std::io::ErrorKind::ConnectionAborted => {
                                app.layout.stopping = true;
                                app.finish_note(cx);
                                match app.layout.protect_draft() {
                                    Ok(()) => cx.quit(),
                                    Err(e) => {
                                        app.layout.error =
                                            Some(report("Could not save the draft. Copy your note before closing Fleetop.", e));
                                        cx.notify();
                                    }
                                }
                                return;
                            }
                            Err(error) => {
                                app.sessions.error =
                                    Some(report("Cannot connect to Fleetop. Restart Fleetop to resume monitoring.", error));
                                app.sessions.sections.clear();
                                app.sessions.network_usage = None;
                            }
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn retry(&mut self, alias: &str, cx: &mut Context<Self>) {
        self.reconnect(vec![alias.to_owned()], cx);
    }

    pub fn retry_all(&mut self, cx: &mut Context<Self>) {
        self.reconnect(vec![], cx);
    }

    fn reconnect(&mut self, aliases: Vec<String>, cx: &mut Context<Self>) {
        let result = Client::connect().and_then(|client| {
            client
                .ok_or_else(|| std::io::Error::other("Fleetop is disconnected."))?
                .reconnect(aliases)
        });
        if let Err(error) = result {
            self.sessions.error = Some(report(
                "Could not reconnect. Check that Fleetop is running and try again.",
                error,
            ));
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests;
