use super::dp;
use crate::update;
use fleetop_core::daemon::{
    Client,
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
}

fn request(action: Action) -> Status {
    #[cfg(debug_assertions)]
    if crate::UI_SMOKE
        .get()
        .is_some_and(|root| root.join("update.ready").is_file())
    {
        return Status {
            phase: Phase::Staged,
            requested: true,
            restart_desktop: true,
            ..Default::default()
        };
    }
    Client::connect()
        .and_then(|client| client.ok_or(std::io::ErrorKind::NotConnected.into()))
        .and_then(|mut client| client.update(action))
        .unwrap_or_else(|_| Status {
            phase: Phase::Failed,
            error: Some("Could not reach Fleetop. Try again.".into()),
            ..Default::default()
        })
}

impl crate::app::Fleetop {
    pub(crate) fn update_changed(&mut self, updates: Entity<Updates>, cx: &mut Context<Self>) {
        cx.notify();
        if !updates.read(cx).status.restart_desktop || self.peek.showing() {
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
                    let message = match app.save_for_update(window, cx) {
                        Ok(true) => {
                            // Only a desktop with a durable session should come back.
                            if request(Action::Reopen).restart_desktop {
                                cx.quit();
                            } else {
                                super::session::Session::clear();
                            }
                            return;
                        }
                        Ok(false) => "Update paused. Finish or cancel the open dialog to continue.",
                        Err(error) => {
                            eprintln!("Cannot save update session: {error}");
                            "Update paused. Fleetop could not save your work. Check disk space and write access."
                        }
                    };
                    updates.update(cx, |state, _| state.status.error = Some(message.into()));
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
            if !attached {
                return;
            }
            let mut action = Action::Status;
            loop {
                let status = cx.background_spawn(async move { request(action) }).await;
                let delay = if status.busy() {
                    Duration::from_millis(250)
                } else if status.restart_desktop {
                    Duration::from_secs(1)
                } else {
                    Duration::from_secs(5)
                };
                if this
                    .update(cx, |state, cx| {
                        if state.status != status || status.restart_desktop {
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
                let bytes = self.status.received;
                lines.push(
                    match self.status.total {
                        Some(size) if size > 0 => format!("Downloading… {}%", bytes * 100 / size),
                        _ => format!("Downloading… {} KiB", bytes / 1024),
                    }
                    .into(),
                );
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
