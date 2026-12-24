//! Restarting into an update, by request or unnoticed in the background.

use super::Fleetop;
use crate::ui::updates::{Outcome, Restart, RestartRequested, Updates};
use gpui_kit::{AppContext, Context, Entity};
use std::time::Duration;

/// Whoever just closed Fleetop may want it back at once.
const SETTLED: Duration = Duration::from_secs(5 * 60);

impl Fleetop {
    pub(super) fn watch_updates(updates: &Entity<Updates>, cx: &mut Context<Self>) {
        cx.subscribe(updates, |app, _, _: &RestartRequested, cx| {
            app.install_update(Restart::Manual, cx)
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(30))
                    .await;
                let alive = this.update(cx, |app, cx| app.install_update(Restart::Background, cx));
                if alive.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    fn settled_in_background(&self, cx: &Context<Self>) -> bool {
        !self.main.open(cx) && !self.peek.showing() && self.last_shown.elapsed() >= SETTLED
    }

    fn install_update(&mut self, request: Restart, cx: &mut Context<Self>) {
        let settled = self.settled_in_background(cx);
        let attempt = self.updates.update(cx, |updates, cx| {
            updates.begin_install(request, settled, || self.sessions.armed_alerts(), cx)
        });
        let Some(attempt) = attempt else { return };
        cx.spawn(async move |this, cx| {
            let staged = cx.background_spawn(async move { attempt.prepare() }).await;
            let _ = this.update(cx, |app, cx| {
                let settled = app.settled_in_background(cx);
                let alerts = app.sessions.armed_alerts();
                let outcome = app.updates.update(cx, |updates, cx| {
                    updates.finish_install(staged, settled, alerts, cx)
                });
                match outcome {
                    Outcome::Stay => {}
                    Outcome::Retry => app.install_update(request, cx),
                    Outcome::Restart => {
                        if app.finish_note(cx) {
                            cx.quit();
                        }
                    }
                }
            });
        })
        .detach();
    }
}
