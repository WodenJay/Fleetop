use super::Fleetop;
use crate::{
    model::Snapshot,
    monitor,
    settings::{Layout, Section},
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
}

impl<T> Default for Sessions<T> {
    fn default() -> Self {
        Self {
            sections: Vec::new(),
            tasks: HashMap::new(),
        }
    }
}

impl<T> Sessions<T> {
    pub(crate) fn sections(&self) -> &[Section] {
        &self.sections
    }

    pub(super) fn sync(
        &mut self,
        aliases: &[String],
        layout: &mut Layout,
        mut start: impl FnMut(&str) -> T,
    ) {
        self.tasks.retain(|alias, _| !layout.hidden.contains(alias));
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

    fn update(
        &mut self,
        layout: &mut Layout,
        alias: &str,
        update: Result<Snapshot, String>,
    ) -> Option<Instant> {
        let host = self.host_mut(alias)?;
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
        retry_at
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
                            app.sessions.update(&mut app.layout, &name, Ok(reading));
                            cx.notify();
                        })
                        .is_err()
                    {
                        return;
                    }
                }
                let Err(error) = worker.await else { return };
                let Ok(Some(retry_at)) = this.update(cx, |app, cx| {
                    let retry_at =
                        app.sessions
                            .update(&mut app.layout, &name, Err(error.to_string()));
                    cx.notify();
                    retry_at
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
