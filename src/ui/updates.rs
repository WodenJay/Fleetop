use crate::update::{self, Release, Verified};
use gpui_kit::{
    component::{
        WindowExt,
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

    pub fn available(&self) -> bool {
        self.release.is_some()
    }

    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.available() && self.busy.is_none() {
            self.check(true, cx);
        }
        let panel = cx.entity();
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .title("Fleetop updates")
                .width(px(400.))
                .child(panel.clone())
        });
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
        let mut panel = div().flex().flex_col().gap_3();
        if let Some(release) = &self.release {
            panel = panel
                .child(format!("Fleetop {} is available", release.tag_name))
                .child(
                    div()
                        .id("release-notes")
                        .max_h(px(130.))
                        .overflow_y_scroll()
                        .child(release.body.clone().unwrap_or_default()),
                );
        }
        if let Some(busy) = &self.busy {
            return panel.child(busy.clone());
        }
        if let Some(error) = &self.error {
            panel = panel.child(error.clone());
        }
        let action = Button::new("update-action").primary();
        if !self.available() {
            return if self.error.is_some() {
                panel.child(
                    action
                        .label("Retry")
                        .on_click(cx.listener(|state, _, _, cx| state.check(true, cx))),
                )
            } else {
                panel.child(concat!(
                    "Fleetop ",
                    env!("CARGO_PKG_VERSION"),
                    " is up to date."
                ))
            };
        }
        if !update::DISTRIBUTION {
            const INSTALL: &str = "cargo install fleetop --locked --force";
            return panel
                .child(INSTALL)
                .child(action.label("Copy command").on_click(|_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(INSTALL.into()))
                }));
        }
        if self.package.is_some() {
            panel.child(
                action
                    .label("Restart to Update")
                    .on_click(cx.listener(|state, _, _, cx| state.restart(cx))),
            )
        } else {
            panel
                .child(
                    action
                        .label("Update")
                        .on_click(cx.listener(|state, _, _, cx| state.download(cx))),
                )
                .child(
                    Button::new("manual-download")
                        .ghost()
                        .label("Download manually")
                        .on_click(|_, _, cx| cx.open_url(update::RELEASES)),
                )
        }
    }
}
