//! Restarting into an update, by request or unnoticed in the background.

use super::Fleetop;
use crate::{
    ui::updates::{RestartRequested, Updates},
    update::{self, Resume},
};
use gpui_kit::{AppContext, Context, Entity};
use std::time::Duration;

/// Whoever just closed Fleetop may want it back at once.
const SETTLED: Duration = Duration::from_secs(5 * 60);

impl Fleetop {
    pub(super) fn watch_updates(updates: &Entity<Updates>, cx: &mut Context<Self>) {
        cx.subscribe(updates, |app, _, _: &RestartRequested, cx| {
            app.install_update(false, cx)
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(30))
                    .await;
                let alive = this.update(cx, |app, cx| {
                    if app.settled_in_background(cx) && app.updates.read(cx).installs_itself() {
                        app.install_update(true, cx);
                    }
                });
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

    fn install_update(&mut self, background: bool, cx: &mut Context<Self>) {
        let Some((tag, package)) = self.updates.update(cx, Updates::begin_install) else {
            return;
        };
        let alerts = self.sessions.armed_alerts();
        let resume = Resume {
            background,
            alerts: alerts.clone(),
            error: None,
        };
        cx.spawn(async move |this, cx| {
            let (package, prepared) = cx
                .background_spawn(async move {
                    let prepared = update::prepare(&package, &resume);
                    (package, prepared)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                let error;
                let mut again = false;
                match prepared {
                    Ok(prepared) => {
                        // Staging takes a while, so the user may have come back, and the
                        // helper already holds the alerts as they were.
                        let returned = background && !app.settled_in_background(cx);
                        again = !returned && app.sessions.armed_alerts() != alerts;
                        // Without this record, a version that cannot start would be
                        // installed again and again.
                        let recorded = if returned || again {
                            Ok(())
                        } else {
                            update::remember_attempt(&tag)
                        };
                        if returned || again || (background && recorded.is_err()) {
                            error = recorded.err();
                            cx.background_spawn(async move { prepared.cancel() })
                                .detach();
                        } else {
                            match prepared.commit() {
                                Ok(()) => {
                                    app.finish_note(cx);
                                    return cx.quit();
                                }
                                Err(err) => error = Some(err),
                            }
                        }
                    }
                    Err(err) => {
                        let _ = update::remember_attempt(&tag);
                        error = Some(err);
                    }
                }
                app.updates
                    .update(cx, |updates, cx| updates.end_install(package, error, cx));
                if again {
                    app.install_update(background, cx);
                }
            });
        })
        .detach();
    }
}
