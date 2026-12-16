mod chart;
mod dashboard;
pub(crate) mod detail;
mod metrics;
pub(crate) mod motion;
mod organize;
pub(crate) mod settings;
pub(crate) mod theme;
mod titlebar;
pub(crate) mod updates;

use crate::{
    app::Fleetop,
    model::{GpuIssue, Snapshot},
};
use gpui_kit::{assets::IconName, component::Icon, prelude::*, *};

use theme::{Colors, dp, palette, scale};

const MONO: &str = if cfg!(target_os = "windows") {
    "Consolas"
} else if cfg!(target_os = "macos") {
    "Menlo"
} else {
    "monospace"
};

fn row() -> Div {
    div().flex().items_center()
}
/// A text button that leaves the current layer, with its Esc hint.
fn back_link(id: &'static str, label: &'static str, p: Colors) -> Stateful<Div> {
    row()
        .id(id)
        .h(dp(28.))
        .gap(dp(7.))
        .cursor_pointer()
        .text_color(rgb(p.secondary))
        .hover(move |d| d.text_color(rgb(p.text)))
        .child(Icon::new(IconName::ArrowLeft).size(dp(15.)))
        .child(label)
        .child(
            div()
                .rounded(dp(4.))
                .border_1()
                .border_color(rgb(p.line))
                .px(dp(4.))
                .text_size(dp(11.))
                .child("Esc"),
        )
}
fn dot(color: u32) -> Div {
    div()
        .size(dp(6.))
        .flex_shrink_0()
        .rounded_full()
        .bg(rgb(color))
}

fn status_dot(host: &Snapshot, p: Colors) -> Div {
    dot(if host.live() { p.online } else { p.muted })
}

fn status(host: &Snapshot, p: Colors) -> Option<Div> {
    let message = div()
        .text_size(dp(11.5))
        .text_color(rgb(p.secondary))
        .line_height(dp(17.));
    if let Some(failure) = &host.failure {
        let label = match failure.retry_at {
            None => "Unreachable".to_owned(),
            Some(at) => {
                let remaining = at.saturating_duration_since(std::time::Instant::now());
                if remaining.is_zero() {
                    "Unreachable · Retrying…".to_owned()
                } else {
                    format!(
                        "Unreachable · Retry in {}s",
                        remaining.as_secs_f32().ceil() as u64
                    )
                }
            }
        };
        return Some(
            message
                .child(div().text_color(rgb(p.error)).child(label))
                .child(
                    div()
                        .font_family(MONO)
                        .child(format!("SSH: {}", failure.error)),
                )
                .when_some(host.last_seen, |view, seen| {
                    let (h, m, s) = seen.to_hms();
                    view.child(format!(
                        "Stale · Last seen {} {h:02}:{m:02}:{s:02} UTC",
                        seen.date()
                    ))
                }),
        );
    }
    let label = match host.gpu_issue {
        Some(GpuIssue::MissingTool) => "nvidia-smi not found",
        Some(GpuIssue::Driver) => "NVIDIA driver or GPU query failed",
        Some(GpuIssue::NoDevices) => "No GPUs detected",
        None if !host.live() => "Connecting…",
        None => return None,
    };
    Some(message.child(label))
}

impl Render for Fleetop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let now = std::time::Instant::now();
        if self.motion.switch_remaining().is_some() {
            window.request_animation_frame();
        } else {
            self.motion.switched = None;
        }
        if self
            .motion
            .fold
            .as_ref()
            .is_some_and(dashboard::Fold::active)
        {
            window.request_animation_frame();
        } else {
            self.motion.fold.take_if(|f| !f.held(&self.motion.reorder));
        }
        for host in self.sessions.sections().iter().flat_map(|s| &s.hosts) {
            if self.motion.update(host, now) {
                window.request_animation_frame();
            }
        }
        // Breakpoints and content widths are in dp, so Large reflows like a narrower window.
        let width = f32::from(window.viewport_size().width) / scale(window);
        let query = self.search.read(cx).value().trim().to_lowercase();
        if let Some(detail) = &self.detail
            && detail.closing
            && !dashboard::card_visible(
                self.sessions.sections(),
                &self.layout,
                &query,
                &detail.alias,
            )
        {
            self.detail = None;
        }
        self.reorder_frame(width, window, cx);
        let layer = self.detail_layer(width, window, cx);
        div()
            .capture_key_down(cx.listener(|app, event: &KeyDownEvent, window, cx| {
                if app.picker_key(&event.keystroke.key, window, cx) {
                    cx.stop_propagation();
                    return;
                }
                if event.keystroke.key != "escape" {
                    return;
                }
                if app.finish_drag(false, cx) {
                    cx.stop_propagation();
                    return;
                }
                if app.settings.is_some() {
                    app.toggle_settings(window, cx);
                } else if app.detail.is_some() {
                    app.close_detail(cx);
                } else {
                    return;
                }
                cx.stop_propagation();
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(p.bg))
            .text_color(rgb(p.text))
            .text_size(dp(13.))
            .child(self.titlebar(width, cx))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.dashboard(width, &query, window, cx))
                    .children(layer)
                    .children(self.settings_layer(cx)),
            )
            .child(self.drag_layer(width, cx))
    }
}
