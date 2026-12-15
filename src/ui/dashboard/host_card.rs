use gpui_kit::{prelude::*, *};

use super::{gpu_cell::cell, layout::columns};
use crate::{
    model::{Memory, Snapshot},
    ui::{LINE, MINE, MONO, MUTED, ONLINE, PANEL, SECONDARY, dot, row},
};

pub(in crate::ui) fn percent(value: Option<u8>) -> String {
    value.map_or_else(|| "—".into(), |n| format!("{n}%"))
}

pub(in crate::ui) fn memory(memory: &Memory) -> String {
    let gb =
        |mib: Option<u64>| mib.map_or_else(|| "—".into(), |n| format!("{:.0}", n as f64 / 1024.));
    format!("{}/{} GB", gb(memory.used_mib), gb(memory.total_mib))
}

pub(in crate::ui) fn track(height: f32) -> Div {
    row()
        .h(px(height))
        .rounded_full()
        .overflow_hidden()
        .bg(rgb(LINE))
}

pub(in crate::ui) fn segment(fraction: f32, color: u32) -> Div {
    div()
        .h_full()
        .w(relative(fraction.clamp(0., 1.)))
        .bg(rgb(color))
}

pub(super) fn card(
    host: &Snapshot,
    width: f32,
    detail: Option<&crate::ui::detail::Detail>,
    cx: &Context<crate::app::Fleetop>,
) -> impl IntoElement {
    let alias = host.alias.clone();
    let bounds = detail
        .filter(|d| d.alias == alias)
        .map(|d| d.origin.clone())
        .unwrap_or_default();
    let measured = bounds.clone();
    let count = host.gpus.len();
    let cols = columns(count, width);
    let basis = 92. * cols as f32 + 6. * (cols - 1) as f32 + 26.;
    let model = host.gpus.first().map_or("—", |g| g.model.as_str());
    let header = div()
        .line_height(px(17.))
        .child(
            row()
                .gap(px(8.))
                .text_size(px(13.5))
                .font_weight(FontWeight::SEMIBOLD)
                .child(dot(ONLINE))
                .child(div().truncate().child(host.alias.clone())),
        )
        .child(
            div()
                .mt(px(3.))
                .text_size(px(11.5))
                .text_color(rgb(MUTED))
                .truncate()
                .child(format!("{model}  ×{count}")),
        );
    let ram = &host.ram;
    let mine = host.mine();
    let busy = host.gpus.iter().filter(|g| !g.idle()).count();
    let metrics =
        row()
            .gap(px(6.))
            .h(px(18.))
            .whitespace_nowrap()
            .overflow_hidden()
            .text_size(px(11.))
            .text_color(rgb(MUTED))
            .child("CPU")
            .child(
                div()
                    .font_family(MONO)
                    .text_color(rgb(SECONDARY))
                    .child(percent(host.cpu_percent)),
            )
            .child(div().ml(px(8.)).child("RAM"))
            .child(track(4.).w(px(38.)).flex_shrink_0().when_some(
                ram.used_mib.zip(ram.total_mib),
                |bar, (used, total)| {
                    bar.child(segment(used as f32 / total.max(1) as f32, SECONDARY))
                },
            ))
            .child(
                div()
                    .font_family(MONO)
                    .text_color(rgb(SECONDARY))
                    .child(memory(ram)),
            )
            .when(cols >= 4, |r| {
                r.child(div().flex_1())
                    .child(
                        div()
                            .ml(px(8.))
                            .font_family(MONO)
                            .child(format!("{busy}/{count} in use")),
                    )
                    .when(mine > 0, |r| {
                        r.child(
                            row()
                                .gap(px(4.))
                                .text_color(rgb(MINE))
                                .child(dot(MINE))
                                .child(format!("{mine} yours")),
                        )
                    })
            });
    div()
        .id(SharedString::from(alias.clone()))
        .relative()
        .cursor_pointer()
        .on_click(cx.listener(move |app, event: &ClickEvent, window, cx| {
            if !event.is_right_click() && !event.is_middle_click() {
                app.open_detail(alias.clone(), bounds.clone(), window, cx);
            }
        }))
        .child(
            canvas(move |bounds, _, _| measured.set(bounds), |_, _, _, _| {})
                .absolute()
                .inset_0(),
        )
        .flex()
        .flex_col()
        .flex_grow(count as f32)
        .flex_basis(px(basis))
        .min_w(px(width.min(272.)))
        .max_w(px((basis * 1.4).max(272.)))
        .line_height(px(16.))
        .gap(px(10.))
        .p(px(12.))
        .rounded(px(14.))
        .bg(rgb(PANEL))
        .border_1()
        .border_color(rgb(LINE))
        .hover(|card| card.border_color(rgb(0x454851)))
        .child(header)
        .child(metrics)
        .child(
            div()
                .grid()
                .grid_cols(cols as u16)
                .gap(px(6.))
                .children(host.gpus.iter().map(|gpu| cell(gpu, &host.ssh_user))),
        )
}
