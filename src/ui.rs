mod dashboard;
pub(crate) mod detail;
mod theme;
mod titlebar;

use crate::{
    app::Fleetop,
    model::{GpuIssue, Snapshot},
};
use gpui_kit::{prelude::*, *};

const TEXT: u32 = 0xededef;
const SECONDARY: u32 = 0xa0a3aa;
const MUTED: u32 = 0x898c95;
const PANEL: u32 = 0x131418;
const LINE: u32 = 0x292b31;
const MINE: u32 = 0x9da5ff;
const ONLINE: u32 = 0x56d6a0;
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
fn dot(color: u32) -> Div {
    div()
        .size(px(6.))
        .flex_shrink_0()
        .rounded_full()
        .bg(rgb(color))
}

fn status_dot(host: &Snapshot) -> Div {
    dot(if host.live() { ONLINE } else { MUTED })
}

fn status(host: &Snapshot) -> Option<Div> {
    let message = div()
        .text_size(px(11.5))
        .text_color(rgb(SECONDARY))
        .line_height(px(17.));
    if let Some(failure) = &host.failure {
        let remaining = failure
            .retry_at
            .saturating_duration_since(std::time::Instant::now());
        let retry = if remaining.is_zero() {
            "Retrying…".to_owned()
        } else {
            format!("Retry in {}s", remaining.as_secs_f32().ceil() as u64)
        };
        return Some(
            message
                .child(
                    div()
                        .text_color(rgb(0xf29b91))
                        .child(format!("Unreachable · {retry}")),
                )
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
        let width = f32::from(window.viewport_size().width);
        let layer = self.detail_layer(width, window, cx);
        div()
            .capture_key_down(cx.listener(|app, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && app.detail.is_some() {
                    app.close_detail(cx);
                    cx.stop_propagation();
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x0b0c0e))
            .text_color(rgb(TEXT))
            .text_size(px(13.))
            .child(self.titlebar(width, cx))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.dashboard(width, cx))
                    .children(layer),
            )
    }
}
