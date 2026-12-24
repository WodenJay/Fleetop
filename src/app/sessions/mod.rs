use super::Fleetop;
use crate::{
    model::Snapshot,
    monitor,
    settings::{IgnoreRule, Layout, Section},
};
use gpui_kit::{AppContext, Context, Task};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

pub(crate) struct Sessions<T> {
    sections: Vec<Section>,
    // Keep the handle after retry exhaustion: regrouping must not restart the host.
    tasks: HashMap<String, T>,
    // Remember one free sample to ignore brief idle gaps between jobs.
    alerts: HashMap<String, bool>,
}

#[derive(Default)]
struct Outcome {
    retry_at: Option<Instant>,
    alert_fired: bool,
}

impl<T> Default for Sessions<T> {
    fn default() -> Self {
        Self {
            sections: Vec::new(),
            tasks: HashMap::new(),
            alerts: HashMap::new(),
        }
    }
}

fn apply_rules(host: &mut Snapshot, rules: &[IgnoreRule]) {
    if rules.is_empty() && host.ignored_processes.is_empty() {
        return;
    }
    let Some(jobs) = &mut host.processes else {
        return;
    };
    jobs.append(&mut host.ignored_processes);
    host.ignored_processes
        .extend(jobs.extract_if(.., |job| rules.iter().any(|rule| rule.matches(job))));
    host.refresh_allocations();
}

impl<T> Sessions<T> {
    pub(crate) fn set_ignored(
        &mut self,
        layout: &mut Layout,
        alias: &str,
        rule: &IgnoreRule,
        ignored: bool,
    ) {
        layout.set_ignored(alias, rule, ignored);
        if let Some(host) = self.host_mut(alias) {
            apply_rules(host, layout.ignored(alias));
        }
        if let Some(previous_free) = self.alerts.get_mut(alias) {
            *previous_free = false;
        }
    }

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

    /// Arms the alerts that were armed before an update, as far as the servers remain.
    pub(super) fn resume_alerts(&mut self, aliases: Vec<String>) {
        for alias in aliases {
            if self.tasks.contains_key(&alias) {
                self.set_alert(&alias, true);
            }
        }
    }

    fn take_ready_alert(&mut self, alias: &str, reading: Option<&Snapshot>) -> bool {
        let Some(previous_free) = self.alerts.get_mut(alias) else {
            return false;
        };
        let free = reading.is_some_and(|host| host.live() && host.free_gpus() > 0);
        if free && *previous_free {
            self.alerts.remove(alias);
            return true;
        }
        *previous_free = free;
        false
    }

    pub(super) fn sync(
        &mut self,
        aliases: &[String],
        layout: &mut Layout,
        mut start: impl FnMut(&str) -> T,
    ) {
        self.tasks.retain(|alias, _| !layout.hidden.contains(alias));
        self.alerts
            .retain(|alias, _| self.tasks.contains_key(alias));
        let mut hosts: Vec<_> = self
            .sections
            .drain(..)
            .flat_map(|s| s.hosts)
            .filter(|h| self.tasks.contains_key(&h.alias))
            .collect();
        for alias in aliases {
            if !layout.hidden.contains(alias) && !self.tasks.contains_key(alias) {
                self.tasks.insert(alias.clone(), start(alias));
                hosts.push(Snapshot {
                    alias: alias.clone(),
                    ..Default::default()
                });
            }
        }
        self.sections = layout.regroup(hosts);
    }

    fn host_mut(&mut self, alias: &str) -> Option<&mut Snapshot> {
        self.sections
            .iter_mut()
            .flat_map(|s| &mut s.hosts)
            .find(|h| h.alias == alias)
    }

    pub(super) fn retry(&mut self, alias: &str, start: impl FnOnce(&str) -> T) -> bool {
        let Some(failure) = self
            .host_mut(alias)
            .and_then(|host| host.failure.as_mut())
            .filter(|failure| failure.can_retry_now())
        else {
            return false;
        };
        failure.retry_now();
        self.tasks.insert(alias.into(), start(alias));
        true
    }

    fn retryable(&self) -> impl Iterator<Item = &Snapshot> {
        self.hosts()
            .filter(|h| h.failure.as_ref().is_some_and(|f| f.can_retry_now()))
    }

    pub(crate) fn can_retry_any(&self) -> bool {
        self.retryable().next().is_some()
    }

    pub(super) fn retry_all(&mut self, mut start: impl FnMut(&str) -> T) {
        let aliases: Vec<_> = self.retryable().map(|h| h.alias.clone()).collect();
        for alias in aliases {
            self.retry(&alias, &mut start);
        }
    }

    fn update(
        &mut self,
        layout: &mut Layout,
        alias: &str,
        mut update: Result<Snapshot, String>,
    ) -> Outcome {
        if let Ok(reading) = &mut update {
            apply_rules(reading, layout.ignored(alias));
        }
        let alert_fired = self.take_ready_alert(alias, update.as_ref().ok());
        let Some(host) = self.host_mut(alias) else {
            return Outcome::default();
        };
        let moved = host.failure.is_some() != update.is_err();
        let retry_at = match update {
            Ok(reading) => {
                host.observe(reading);
                None
            }
            Err(error) => host.fail(error),
        };
        if moved {
            let hosts = self.sections.drain(..).flat_map(|s| s.hosts).collect();
            self.sections = layout.regroup(hosts);
        }
        Outcome {
            retry_at,
            alert_fired,
        }
    }
}

impl Fleetop {
    pub(super) fn start(alias: &str, cx: &mut Context<Self>) -> Task<()> {
        let name = alias.to_owned();
        cx.spawn(async move |this, cx| {
            loop {
                let (tx, rx) = async_channel::bounded(1);
                let worker = cx.background_spawn(monitor::run(name.clone(), tx));
                while let Ok(reading) = rx.recv().await {
                    if this
                        .update(cx, |app, cx| {
                            if app
                                .sessions
                                .update(&mut app.layout, &name, Ok(reading))
                                .alert_fired
                            {
                                crate::sounds::play(app.layout.alert_sound);
                            }
                            cx.notify();
                        })
                        .is_err()
                    {
                        return;
                    }
                }
                let Err(error) = worker.await else { return };
                eprintln!("Monitoring {name:?} failed: {error:?}");
                let message = monitor::failure_message(&error);
                let Ok(Some(retry_at)) = this.update(cx, |app, cx| {
                    let outcome = app
                        .sessions
                        .update(&mut app.layout, &name, Err(message.into()));
                    cx.notify();
                    outcome.retry_at
                }) else {
                    return;
                };
                while Instant::now() < retry_at {
                    cx.background_executor()
                        .timer(
                            retry_at
                                .saturating_duration_since(Instant::now())
                                .min(Duration::from_secs(1)),
                        )
                        .await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        return;
                    }
                }
            }
        })
    }
}

#[cfg(test)]
mod tests;
