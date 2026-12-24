use super::Fleetop;
use crate::{
    model::{Confirmation, Snapshot},
    settings::{Layout, Section},
};
use fleetop_core::daemon::Client;
use gpui_kit::Context;
use std::collections::HashMap;

#[derive(Default)]
pub(crate) struct Sessions {
    run_id: Option<u64>,
    sections: Vec<Section>,
    alerts: HashMap<String, Confirmation>,
    pub(crate) error: Option<String>,
}

impl Sessions {
    pub(crate) fn sections(&self) -> &[Section] {
        &self.sections
    }

    pub(crate) fn hosts(&self) -> impl Iterator<Item = &Snapshot> {
        self.sections.iter().flat_map(|s| &s.hosts)
    }

    pub(crate) fn alert_armed(&self, alias: &str) -> bool {
        self.alerts.contains_key(alias)
    }

    pub(crate) fn set_alert(&mut self, alias: &str, armed: bool) {
        if armed {
            self.alerts.entry(alias.into()).or_default();
        } else {
            self.alerts.remove(alias);
        }
    }

    pub(super) fn armed_alerts(&self) -> Vec<String> {
        let mut aliases: Vec<_> = self.alerts.keys().cloned().collect();
        aliases.sort();
        aliases
    }

    pub(super) fn resume_alerts(&mut self, aliases: Vec<String>) {
        for alias in aliases {
            if self.hosts().any(|host| host.alias == alias) {
                self.set_alert(&alias, true);
            }
        }
    }

    pub(crate) fn reset_confirmation(&mut self, alias: &str) {
        if let Some(alert) = self.alerts.get_mut(alias) {
            *alert = Confirmation::default();
        }
    }

    fn begin_run(&mut self, id: u64) -> bool {
        if self.run_id == Some(id) {
            return false;
        }
        self.run_id = Some(id);
        self.sections.clear();
        for alert in self.alerts.values_mut() {
            *alert = Confirmation::default();
        }
        true
    }

    fn replace(&mut self, hosts: Vec<Snapshot>, layout: &mut Layout) -> bool {
        let mut fired = false;
        self.alerts.retain(|alias, alert| {
            let Some(host) = hosts.iter().find(|h| &h.alias == alias) else {
                return false;
            };
            // A preference edit or another server's sample can repeat this reading.
            let previous = self
                .sections
                .iter()
                .flat_map(|s| &s.hosts)
                .find(|h| &h.alias == alias);
            if host.live()
                && previous.is_some_and(|old| old.live() && old.last_seen == host.last_seen)
            {
                return true;
            }
            let ready = alert.observe(Some(host));
            fired |= ready;
            !ready
        });
        self.sections = layout.regroup(hosts);
        fired
    }

    pub(super) fn regroup(&mut self, layout: &mut Layout) {
        let hosts = self
            .sections
            .drain(..)
            .flat_map(|s| s.hosts)
            .filter(|host| !layout.hidden.contains(&host.alias))
            .collect();
        self.alerts
            .retain(|alias, _| !layout.hidden.contains(alias));
        self.sections = layout.regroup(hosts);
    }

    pub(crate) fn can_retry_any(&self) -> bool {
        self.hosts()
            .any(|h| h.failure.as_ref().is_some_and(|f| f.can_retry_now()))
    }
}

impl Fleetop {
    pub(super) fn subscribe(alerts: Vec<String>, cx: &mut Context<Self>) {
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let run = || -> std::io::Result<()> {
                let mut client = Client::start()?;
                let mut feed = client.dashboard();
                while !tx.is_closed() {
                    let frame = feed.next_frame()?;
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
        cx.spawn(async move |this, cx| {
            let mut alerts = Some(alerts);
            while let Ok(result) = rx.recv().await {
                if this
                    .update(cx, |app, cx| {
                        match result {
                            Ok(frame) => {
                                if app.sessions.begin_run(frame.run_id) {
                                    app.layout.reset_revision();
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
                                        app.sessions.reset_confirmation(alias);
                                        app.motion.invalidate(alias);
                                    }
                                }
                                if !app.layout.accept(frame.settings_revision, frame.settings) {
                                    return;
                                }
                                app.aliases = frame.aliases;
                                app.motion.retain_visible(&app.layout);
                                app.selection.retain_visible(&app.layout);
                                if app.sessions.replace(frame.hosts, &mut app.layout)
                                    && crate::UI_SMOKE.get().is_none()
                                {
                                    crate::sounds::play(app.layout.alert_sound);
                                }
                                if let Some(alerts) = alerts.take() {
                                    app.sessions.resume_alerts(alerts);
                                }
                            }
                            Err(error) => {
                                app.sessions.error =
                                    Some(format!("Cannot connect to Fleetop: {error}"));
                                app.sessions.sections.clear();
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
            self.sessions.error = Some(format!("Could not reconnect: {error}"));
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests;
