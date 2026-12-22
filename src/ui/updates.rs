use super::dp;
use crate::{
    settings::UpdateMode,
    update::{self, Release, Verified},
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

/// Asks the app to restart into the downloaded update.
pub struct RestartRequested;

impl EventEmitter<RestartRequested> for Updates {}

#[derive(Default)]
pub struct Updates {
    mode: UpdateMode,
    release: Option<Release>,
    busy: Option<String>,
    error: Option<String>,
    package: Option<Verified>,
    /// Why the last installation failed. A later check does not clear it.
    failure: Option<String>,
    /// Installing `release` has failed before, so that is up to the user now.
    attempted: bool,
}

impl Updates {
    pub fn new(mode: UpdateMode, failure: Option<String>, cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            // Hourly, so that a failed check or download is soon made up for.
            while this.update(cx, Self::tick).is_ok() {
                cx.background_executor()
                    .timer(Duration::from_secs(60 * 60))
                    .await;
            }
        })
        .detach();
        Self {
            mode,
            failure: failure.map(|error| {
                format!(
                    "Update failed, so Fleetop went back to {}: {error}",
                    env!("CARGO_PKG_VERSION")
                )
            }),
            ..Self::default()
        }
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        if update::due() {
            self.check(cx);
        } else {
            self.download_unasked(cx);
        }
    }

    pub fn set_mode(&mut self, mode: UpdateMode, cx: &mut Context<Self>) {
        self.mode = mode;
        self.download_unasked(cx);
    }

    fn automatic(&self) -> bool {
        self.mode == UpdateMode::Automatic && !self.attempted
    }

    fn download_unasked(&mut self, cx: &mut Context<Self>) {
        if update::DISTRIBUTION && self.automatic() && self.busy.is_none() && self.package.is_none()
        {
            self.download(cx);
        }
    }

    /// Whether an update waits for the app to be in the background.
    pub fn installs_itself(&self) -> bool {
        self.automatic() && self.busy.is_none() && self.package.is_some()
    }

    fn found(&mut self, release: Option<Release>, cx: &mut Context<Self>) {
        let tag = |release: &Option<Release>| release.as_ref().map(|r| r.tag_name.clone());
        let found = tag(&release);
        if found != tag(&self.release) {
            self.package = None;
        }
        self.release = release;
        self.attempted = found.as_deref().is_some_and(update::attempted);
        if !self.attempted {
            self.failure = None;
        } else if self.failure.is_none() {
            self.failure = Some("The last attempt to install it failed.".into());
        }
        self.download_unasked(cx);
    }

    /// Settings may open long after the throttled startup check skipped the request.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.available() && self.busy.is_none() {
            self.check(cx);
        }
    }

    pub fn available(&self) -> bool {
        self.release.is_some()
    }

    fn check(&mut self, cx: &mut Context<Self>) {
        self.busy = Some("Checking for updates…".into());
        self.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async { update::check() }).await;
            let _ = this.update(cx, |state, cx| {
                state.busy = None;
                match result {
                    Ok(release) => state.found(release, cx),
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

    pub fn begin_install(&mut self, cx: &mut Context<Self>) -> Option<(String, Verified)> {
        let tag = self.release.as_ref()?.tag_name.clone();
        let package = self.package.take()?;
        self.error = None;
        self.failure = None;
        self.busy = Some("Installing…".into());
        cx.notify();
        Some((tag, package))
    }

    /// The app keeps running: the installation was called off, or failed.
    pub fn end_install(
        &mut self,
        package: Verified,
        error: Option<anyhow::Error>,
        cx: &mut Context<Self>,
    ) {
        self.busy = None;
        self.package = Some(package);
        if let Some(error) = error {
            self.attempted = true;
            self.failure = Some(format!("Install failed: {error:#}"));
        }
        cx.notify();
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
            if let Some(failure) = &self.failure {
                lines.push(failure.clone().into());
            }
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
                        .on_click(cx.listener(|state, _, _, cx| state.check(cx))),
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
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(RestartRequested))),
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
