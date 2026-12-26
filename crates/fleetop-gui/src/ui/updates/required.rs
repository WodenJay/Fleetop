use super::{Action, Phase, Recovery, download_progress};
use crate::{
    app::Fleetop,
    ui::{dp, palette, row, scale, titlebar::LOGO},
};
use gpui_kit::{
    assets::IconName,
    component::{
        Icon, TitleBar, WindowExt,
        button::{Button, ButtonVariants},
    },
    prelude::*,
    *,
};

impl Fleetop {
    pub(crate) fn require_update(&mut self, version: &str, cx: &mut Context<Self>) {
        self.layout.incompatible = Some(version.to_owned());
        // Take drafts out of floating layers before they can obscure the prompt.
        self.finish_note(cx);
        self.suspended_dialog = self.dialog_draft(cx);
        let _ = self.main.handle().update(cx, |_, window, cx| {
            if self.suspended_dialog.is_some() {
                window.close_all_dialogs(cx);
            }
            window.blur(cx);
        });
        if !self.main.open(cx) || self.peek.showing() {
            let view = cx.entity();
            cx.spawn(async move |_, cx| {
                crate::peek::dismiss(&view, cx).await;
                crate::app::window::show(&view, cx).await;
            })
            .detach();
        }
        cx.notify();
    }

    pub(crate) fn quit_disconnected(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if matches!(
            self.handoff_for_update(window, cx, || true),
            Ok(super::Handoff::Ready)
        ) {
            cx.quit();
            return true;
        }
        self.updates.update(cx, |state, _| {
            state.recovery = Recovery::Failed(
                "Could not save your work. Check disk space and write access, then try again."
                    .into(),
            );
        });
        cx.notify();
        false
    }

    pub(in crate::ui) fn disconnected(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let width = f32::from(self.content_size(window).width) / scale(window);
        let modal = self.sessions.connected();
        let header = TitleBar::new()
            .on_close_window(cx.listener(|app, _, window, cx| app.hide(window, cx)))
            .h(dp(50.))
            .bg(rgb(p.title))
            .border_b_1()
            .border_color(rgb(p.line))
            .child(
                row()
                    .px(dp(12.))
                    .gap(dp(9.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(img(LOGO.clone()).size(dp(24.)))
                    .child("Fleetop")
                    .child(
                        div()
                            .rounded_full()
                            .bg(rgb(p.raised))
                            .px(dp(8.))
                            .py(dp(2.))
                            .text_color(rgb(p.secondary))
                            .text_size(dp(10.))
                            .child("DISCONNECTED"),
                    ),
            );
        let body = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .when(modal, |body| {
                body.child(
                    div()
                        .size_full()
                        .flex()
                        .flex_col()
                        .opacity(0.32)
                        .capture_key_down(|event, window, cx| {
                            if event.keystroke.key != "tab" {
                                window.prevent_default();
                                cx.stop_propagation();
                            }
                        })
                        .child(self.dashboard(width, &self.filter(cx), 0., window, cx)),
                )
            })
            .child(
                div()
                    .id("update-required")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .min_h_full()
                            .p(dp(12.))
                            .child(self.update_prompt(modal, width, cx)),
                    ),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(p.bg))
            .text_color(rgb(p.text))
            .text_size(dp(13.))
            .child(header)
            .child(body)
    }

    fn update_prompt(&self, modal: bool, width: f32, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let state = self.updates.read(cx);
        let status = &state.status;
        let failure = match &state.recovery {
            Recovery::Failed(message) => Some(message),
            _ => None,
        };
        let updating = matches!(state.recovery, Recovery::Updating);
        let version = self.layout.incompatible.as_deref().unwrap_or_default();
        let local = env!("CARGO_PKG_VERSION");
        let (title, body) = if updating {
            (
                if status.restart_desktop {
                    "Reopening Fleetop Desktop…"
                } else {
                    "Updating Fleetop Desktop"
                },
                "The desktop app will reopen automatically.".into(),
            )
        } else if modal {
            (
                "Update required",
                format!(
                    "Fleetop Desktop {local} can’t connect to daemon {version}. Update the desktop app to see live data again."
                ),
            )
        } else {
            ("Update Fleetop Desktop", "The daemon has been updated. This version of the desktop app can no longer connect.".into())
        };
        let prompt = div()
            .w_full()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(dp(12.));
        let prompt = if modal {
            prompt
                .max_w(dp(410.))
                .bg(rgb(p.panel))
                .rounded(dp(12.))
                .border_1()
                .border_color(rgb(p.line))
                .shadow_lg()
                .p(dp(if width > 450. { 24. } else { 16. }))
                .child(
                    row()
                        .justify_center()
                        .size(dp(40.))
                        .rounded(dp(11.))
                        .bg(rgb(p.highlight))
                        .text_color(rgb(p.mine))
                        .child(Icon::new(IconName::RefreshCw).size(dp(23.))),
                )
        } else {
            prompt
                .max_w(dp(370.))
                .items_center()
                .text_center()
                .child(img(LOGO.clone()).size(dp(54.)).mb(dp(10.)))
        };
        let prompt = prompt
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(dp(if modal { 20. } else { 23. }))
                    .child(title),
            )
            .child(
                div()
                    .text_color(rgb(p.secondary))
                    .text_size(dp(14.))
                    .line_height(dp(21.))
                    .child(body),
            );
        if updating {
            let progress = if status.restart_desktop {
                1.
            } else {
                status
                    .total
                    .filter(|&n| n > 0)
                    .map_or(0., |n| (status.received as f32 / n as f32).min(1.))
            };
            return prompt
                .when(status.phase == Phase::Downloading, |d| {
                    d.child(download_progress(status))
                })
                .when(status.phase == Phase::Checking, |d| {
                    d.child("Checking for updates…")
                })
                .when(progress > 0., |d| {
                    d.child(
                        div()
                            .w_full()
                            .h(dp(5.))
                            .rounded_full()
                            .bg(rgb(p.raised))
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(progress))
                                    .rounded_full()
                                    .bg(rgb(p.mine)),
                            ),
                    )
                });
        }
        let quit = Button::new("quit-desktop")
            .label("Quit desktop")
            .on_click(cx.listener(|app, _, window, cx| app.hide(window, cx)));
        let update = Button::new("update-desktop")
            .primary()
            .icon(Icon::new(IconName::Download))
            .label(if failure.is_some() {
                "Retry"
            } else {
                "Update & reopen"
            })
            .on_click(cx.listener(|app, _, _, cx| {
                let _ = app.updates.read(cx).requests.try_send(Action::Stage);
            }));
        let buttons = row().gap(dp(10.)).mt(dp(12.));
        prompt
            .when(!modal, |d| {
                d.child(
                    div()
                        .text_color(rgb(p.secondary))
                        .child(format!("Desktop {local}  ·  Daemon {version}")),
                )
            })
            .when_some(failure, |d, error| {
                d.child(div().text_color(rgb(p.error)).child(error.clone()))
            })
            .child(if modal && width >= 360. {
                buttons.justify_end().child(quit.outline()).child(update)
            } else {
                buttons.flex_col().child(update).child(quit.ghost())
            })
    }
}
