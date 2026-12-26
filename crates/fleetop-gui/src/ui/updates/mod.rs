mod required;

use super::{dp, session::Handoff};
use crate::update;
use fleetop_core::daemon::{
    Client, Component,
    update::{Action, Phase, Status},
};
use gpui_kit::{
    component::{
        Sizable,
        button::{Button, ButtonVariants},
    },
    prelude::*,
    *,
};
use std::time::Duration;

pub struct Updates {
    requests: async_channel::Sender<Action>,
    status: Status,
    rolled_back: bool,
    recovery: Recovery,
}

enum Recovery {
    Prompt,
    Updating,
    Failed(String),
}

impl Recovery {
    fn observe(&mut self, action: Action, status: &Status) {
        if action == Action::Stage || matches!(self, Self::Updating) {
            *self = match recovery_error(status) {
                Some(error) => Self::Failed(error.to_owned()),
                None => Self::Updating,
            };
        }
    }
}

fn recovery_error(status: &Status) -> Option<&str> {
    if status.busy() || status.restart_desktop {
        return None;
    }
    Some(
        status
            .error
            .as_deref()
            .unwrap_or("No compatible desktop update is available yet. Try again later."),
    )
}

fn request(action: Action, held: Option<Client>) -> (Status, Option<Client>) {
    #[cfg(debug_assertions)]
    if crate::UI_SMOKE
        .get()
        .is_some_and(|root| root.join("update.ready").is_file())
    {
        return (
            Status {
                phase: Phase::Staged,
                requested: true,
                restart_desktop: true,
                ..Default::default()
            },
            None,
        );
    }
    // An incompatible desktop has no dashboard connection to delay installation.
    // Keep Stage open until the session is durable and Reopen has been acknowledged.
    let staging = held.is_some() || action == Action::Stage;
    let mut client = held.or_else(|| Client::connect_for_update().ok().flatten());
    let status = client
        .as_mut()
        .and_then(|client| client.update(Component::Gui, action).ok())
        .unwrap_or_else(|| Status {
            phase: Phase::Failed,
            error: Some("Could not reach Fleetop. Try again.".into()),
            ..Default::default()
        });
    if !staging || !(status.busy() || status.restart_desktop) {
        client = None;
    }
    (status, client)
}

impl crate::app::Fleetop {
    pub(crate) fn update_changed(&mut self, updates: Entity<Updates>, cx: &mut Context<Self>) {
        cx.notify();
        let state = updates.read(cx);
        if !state.status.restart_desktop
            || self.peek.showing()
            || (self.layout.incompatible.is_some() && matches!(state.recovery, Recovery::Failed(_)))
        {
            return;
        }
        if !self.main.open(cx) {
            if self.finish_note(cx) {
                cx.quit();
            }
            return;
        }
        let view = cx.weak_entity();
        let handle = self.main.handle();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                let _ = view.update(cx, |app, cx| {
                    let schedule = || request(Action::Reopen, None).0.restart_desktop;
                    let message = match app.handoff_for_update(window, cx, schedule) {
                        Ok(Handoff::Ready) => {
                            cx.quit();
                            return;
                        }
                        Ok(Handoff::RestartFailed) => "Could not schedule the restart. Check that Fleetop is running and retry.",
                        Ok(Handoff::CleanupFailed(error)) => {
                            eprintln!("Cannot remove update draft after failed restart: {error}");
                            "Restart failed. Fleetop saved your draft but could not clear it. Check folder permissions before retrying."
                        }
                        Ok(Handoff::Blocked) => "Update paused. Finish or cancel the open dialog to continue.",
                        Err(error) => {
                            eprintln!("Cannot save update session: {error}");
                            "Update paused. Fleetop could not save your work. Check disk space and write access."
                        }
                    };
                    updates.update(cx, |state, _| {
                        state.status.error = Some(message.into());
                        if app.layout.incompatible.is_some() {
                            state.recovery = Recovery::Failed(message.into());
                        }
                    });
                    cx.notify();
                });
            });
        });
    }
}

impl Updates {
    pub fn new(rolled_back: bool, attached: bool, cx: &mut Context<Self>) -> Self {
        let (requests, rx) = async_channel::bounded(1);
        cx.spawn(async move |this, cx| {
            let mut action = if attached {
                Action::Status
            } else {
                // No regular polling on a damaged layout. Recovery can still
                // explicitly start an update through the control channel.
                let Ok(action) = rx.recv().await else { return };
                action
            };
            let mut held = None;
            loop {
                let (status, client) = cx
                    .background_spawn(async move { request(action, held) })
                    .await;
                held = client;
                let delay = if status.busy() {
                    Duration::from_millis(250)
                } else if status.restart_desktop {
                    Duration::from_secs(1)
                } else {
                    Duration::from_secs(5)
                };
                if this
                    .update(cx, |state, cx| {
                        state.recovery.observe(action, &status);
                        if state.status != status
                            || status.restart_desktop
                            || action == Action::Stage
                        {
                            state.status = status;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
                let Ok(next) = futures_lite::future::or(rx.recv(), async {
                    async_io::Timer::after(delay).await;
                    Ok(Action::Status)
                })
                .await
                else {
                    break;
                };
                action = next;
            }
        })
        .detach();
        Self {
            requests,
            status: Status::default(),
            rolled_back,
            recovery: Recovery::Prompt,
        }
    }

    pub fn refresh(&mut self, _: &mut Context<Self>) {
        if !self.available() && !self.status.busy() {
            let _ = self.requests.try_send(Action::Check);
        }
    }

    pub fn available(&self) -> bool {
        self.status.version.is_some()
    }
}

fn download_progress(status: &Status) -> String {
    let bytes = status.received;
    match status.total {
        Some(size) if size > 0 => format!("Downloading… {}%", bytes.saturating_mul(100) / size),
        _ => format!("Downloading… {} KiB", bytes / 1024),
    }
}

impl Render for Updates {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = super::palette(cx);
        let mut lines: Vec<SharedString> = Vec::new();
        let mut actions = Vec::new();
        let action = Button::new("update-action").small().primary();
        if let Some(version) = &self.status.version {
            lines.push(format!("Fleetop {version} is available").into());
        }
        if self.rolled_back {
            lines.push(
                concat!(
                    "Update failed. Fleetop restored version ",
                    env!("CARGO_PKG_VERSION"),
                    "."
                )
                .into(),
            );
        }
        if let Some(error) = &self.status.error {
            lines.push(error.clone().into());
        }
        match self.status.phase {
            Phase::Checking => lines.push("Checking for updates…".into()),
            Phase::Downloading => {
                lines.push(download_progress(&self.status).into());
            }
            Phase::Staged if self.status.restart_desktop => {
                if self.status.error.is_none() {
                    lines.push("Restarting Fleetop to install the update…".into());
                }
            }
            _ if !self.available() => {
                if self.status.phase == Phase::Current {
                    lines.push(
                        concat!("Fleetop ", env!("CARGO_PKG_VERSION"), " is up to date.").into(),
                    );
                }
                actions.push(
                    action
                        .label(if self.status.error.is_some() {
                            "Retry"
                        } else {
                            "Check for updates"
                        })
                        .on_click(cx.listener(|state, _, _, cx| state.refresh(cx))),
                );
            }
            _ if !update::DISTRIBUTION => {
                const INSTALL: &str = "cargo install fleetop-gui --locked --force";
                lines.push(INSTALL.into());
                actions.push(
                    action
                        .label("Copy command")
                        .on_click(|_, _, cx| super::copy(cx, INSTALL.into())),
                );
            }
            _ => {
                if self.status.phase == Phase::Staged {
                    lines.push(
                        if self.status.waiting_for_background {
                            "Ready to install after 5 minutes with no desktop or terminal commands open."
                        } else {
                            "Update verified and ready."
                        }
                        .into(),
                    );
                } else {
                    actions.push(
                        Button::new("manual-download")
                            .small()
                            .ghost()
                            .label("Download manually")
                            .on_click(|_, _, cx| super::open_url(cx, update::RELEASES)),
                    );
                }
                actions.push(
                    action
                        .label("Update")
                        .on_click(cx.listener(|state, _, _, _| {
                            let _ = state.requests.try_send(Action::Stage);
                        })),
                );
            }
        }
        div()
            .flex()
            .flex_col()
            .gap(dp(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(dp(12.))
                    .child(div().flex_1().flex().flex_col().gap(dp(4.)).children(lines))
                    .child(div().flex().gap(dp(8.)).flex_shrink_0().children(actions)),
            )
            .when_some(self.status.notes.clone(), |panel, notes| {
                panel.child(
                    div()
                        .id("release-notes")
                        .max_h(dp(160.))
                        .overflow_y_scroll()
                        .p(dp(10.))
                        .rounded(dp(8.))
                        .border_1()
                        .border_color(rgb(p.line))
                        .text_color(rgb(p.secondary))
                        .child(notes),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, Phase, Recovery, Status, recovery_error};

    #[test]
    fn only_an_explicit_update_takes_over_the_prompt_and_retry_clears_failure() {
        let mut recovery = Recovery::Prompt;
        let busy = Status {
            phase: Phase::Checking,
            ..Default::default()
        };
        recovery.observe(Action::Status, &busy);
        assert!(matches!(recovery, Recovery::Prompt));
        recovery.observe(Action::Stage, &busy);
        assert!(matches!(recovery, Recovery::Updating));
        recovery.observe(
            Action::Status,
            &Status {
                phase: Phase::Failed,
                error: Some("No space".into()),
                ..Default::default()
            },
        );
        recovery.observe(Action::Status, &Status::default());
        assert!(matches!(&recovery, Recovery::Failed(message) if message == "No space"));
        recovery.observe(Action::Stage, &busy);
        assert!(matches!(recovery, Recovery::Updating));
    }

    #[test]
    fn staging_without_a_compatible_release_offers_retry() {
        let status = Status {
            phase: Phase::Current,
            ..Default::default()
        };
        assert_eq!(
            recovery_error(&status),
            Some("No compatible desktop update is available yet. Try again later.")
        );
    }
}
