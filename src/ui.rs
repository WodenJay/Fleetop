mod dashboard;
mod titlebar;

use crate::app::Fleetop;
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

impl Render for Fleetop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = f32::from(window.viewport_size().width);
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x0b0c0e))
            .text_color(rgb(TEXT))
            .text_size(px(13.))
            .child(self.titlebar(width))
            .child(self.dashboard(width, cx))
    }
}
