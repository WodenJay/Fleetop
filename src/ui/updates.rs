use super::dp;
use crate::update::{self, Release, Verified};
use gpui_kit::{
    component::{
        Sizable,
        button::{Button, ButtonVariants},
    },
    prelude::*,
    *,
};

#[derive(Default)]
pub struct Updates {
    release: Option<Release>,
    busy: Option<String>,
    error: Option<String>,
    package: Option<Verified>,
}

impl Updates {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut state = Self::default();
        state.check(false, cx);
        state
    }

    /// Settings may open long after the throttled startup check skipped the request.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.available() && self.busy.is_none() {
            self.check(true, cx);
        }
    }

    pub fn available(&self) -> bool {
        self.release.is_some()
    }

    fn check(&mut self, manual: bool, cx: &mut Context<Self>) {
        self.busy = Some("Checking for updates…".into());
        self.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { update::check(manual) })
                .await;
            let _ = this.update(cx, |state, cx| {
                state.busy = None;
                match result {
                    Ok(release) => state.release = release,
                    Err(e) => state.error = Some(format!("Check failed: {e:#}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn download(&mut self, cx: &mut Context<Self>) {
        let Some(release) = &self.release else { return };
        let tag = release.tag_name.clone();
        self.error = None;
        self.busy = Some("Downloading…".into());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (tx, rx) = async_channel::bounded(1);
            let worker = cx.background_spawn(async move {
                update::download(&tag, |received, total| {
                    let _ = tx.try_send((received, total));
                })
            });
            while let Ok((bytes, total)) = rx.recv().await {
                let _ = this.update(cx, |state, cx| {
                    state.busy = Some(match total {
                        Some(size) if size > 0 => format!("Downloading… {}%", bytes * 100 / size),
                        _ => format!("Downloading… {} KiB", bytes / 1024),
                    });
                    cx.notify();
                });
            }
            let result = worker.await;
            let _ = this.update(cx, |state, cx| {
                state.busy = None;
                match result {
                    Ok(package) => state.package = Some(package),
                    Err(e) => state.error = Some(format!("Download failed: {e:#}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn restart(&mut self, cx: &mut Context<Self>) {
        let Some(package) = self.package.take() else {
            return;
        };
        self.busy = Some("Installing…".into());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { update::restart(package) })
                .await;
            let _ = this.update(cx, |state, cx| match result {
                Ok(()) => cx.quit(),
                Err(e) => {
                    state.busy = None;
                    state.error = Some(format!("Install failed: {e:#}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

impl Render for Updates {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = super::palette(cx);
        let mut lines: Vec<SharedString> = Vec::new();
        let mut actions = Vec::new();
        let action = Button::new("update-action").small().primary();
        if let Some(release) = &self.release {
            lines.push(format!("Fleetop {} is available", release.tag_name).into());
        }
        if let Some(busy) = &self.busy {
            lines.push(busy.clone().into());
        } else {
            if let Some(error) = &self.error {
                lines.push(error.clone().into());
            }
            if !self.available() {
                if self.error.is_none() {
                    lines.push(
                        concat!("Fleetop ", env!("CARGO_PKG_VERSION"), " is up to date.").into(),
                    );
                }
                actions.push(
                    action
                        .label(if self.error.is_some() {
                            "Retry"
                        } else {
                            "Check for updates"
                        })
                        .on_click(cx.listener(|state, _, _, cx| state.check(true, cx))),
                );
            } else if !update::DISTRIBUTION {
                const INSTALL: &str = "cargo install fleetop --locked --force";
                lines.push(INSTALL.into());
                actions.push(action.label("Copy command").on_click(|_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(INSTALL.into()))
                }));
            } else if self.package.is_some() {
                actions.push(
                    action
                        .label("Restart to Update")
                        .on_click(cx.listener(|state, _, _, cx| state.restart(cx))),
                );
            } else {
                actions.push(
                    Button::new("manual-download")
                        .small()
                        .ghost()
                        .label("Download manually")
                        .on_click(|_, _, cx| cx.open_url(update::RELEASES)),
                );
                actions.push(
                    action
                        .label("Update")
                        .on_click(cx.listener(|state, _, _, cx| state.download(cx))),
                );
            }
        }
        let notes = self.release.as_ref().and_then(|r| r.body.clone());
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
            .when_some(notes, |panel, notes| {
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
