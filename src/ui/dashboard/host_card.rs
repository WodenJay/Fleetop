use gpui_kit::{component::menu::ContextMenuExt, prelude::*, *};

use super::{gpu_cell::cell, layout::columns, organize};
use crate::{
    app::Fleetop,
    model::{Memory, Snapshot},
    settings::UNREACHABLE,
    ui::{LINE, MINE, MONO, MUTED, ONLINE, PANEL, SECONDARY, dot, row},
};

pub(super) fn percent(value: Option<u8>) -> String {
    value.map_or_else(|| "—".into(), |n| format!("{n}%"))
}

pub(super) fn memory(memory: &Memory) -> String {
    let gb =
        |mib: Option<u64>| mib.map_or_else(|| "—".into(), |n| format!("{:.0}", n as f64 / 1024.));
    format!("{}/{} GB", gb(memory.used_mib), gb(memory.total_mib))
}

pub(super) fn track(height: f32) -> Div {
    row()
        .h(px(height))
        .rounded_full()
        .overflow_hidden()
        .bg(rgb(LINE))
}

pub(super) fn segment(fraction: f32, color: u32) -> Div {
    div()
        .h_full()
        .w(relative(fraction.clamp(0., 1.)))
        .bg(rgb(color))
}

pub(super) fn card(
    host: &Snapshot,
    width: f32,
    group: &str,
    app: &Fleetop,
    cx: &Context<Fleetop>,
) -> impl IntoElement {
    let name = app.layout.display_name(&host.alias);
    let menu = organize::menu(&host.alias, cx);
    let count = host.gpus.len();
    let cols = columns(count, width);
    let basis = 92. * cols as f32 + 6. * (cols - 1) as f32 + 26.;
    let model = host.gpus.first().map_or("—", |g| g.model.as_str());
    let title = div()
        .flex_1()
        .min_w_0()
        .line_height(px(17.))
        .child(
            row()
                .gap(px(8.))
                .text_size(px(13.5))
                .font_weight(FontWeight::SEMIBOLD)
                .child(dot(ONLINE))
                .child(div().truncate().child(name.to_owned())),
        )
        .child(
            div()
                .mt(px(3.))
                .text_size(px(11.5))
                .text_color(rgb(MUTED))
                .truncate()
                .child(if name == host.alias {
                    format!("{model}  ×{count}")
                } else {
                    format!("{} · {model}  ×{count}", host.alias)
                }),
        );
    let header = row()
        .gap(px(6.))
        .when(group != UNREACHABLE, |r| {
            r.child(organize::grip(&host.alias))
        })
        .child(title)
        .child(organize::overflow(&host.alias, cx));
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
    let card = div()
        .id(SharedString::from(host.alias.clone()))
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
        );
    organize::drop_target(card, group, Some(host.alias.clone()), cx).context_menu(menu)
}
