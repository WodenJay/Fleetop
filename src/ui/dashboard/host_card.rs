use gpui_kit::{component::menu::ContextMenuExt, prelude::*, *};

use super::{gpu_cell::cell, layout::columns, organize};
use crate::{
    app::Fleetop,
    model::Snapshot,
    settings::UNREACHABLE,
    ui::metrics::{memory, percent, ram_bar},
    ui::{MONO, dot, palette, row, status, status_dot},
};

pub(super) fn card(
    host: &Snapshot,
    width: f32,
    group: &str,
    app: &Fleetop,
    cx: &Context<Fleetop>,
) -> impl IntoElement {
    let p = palette(cx);
    let alias = host.alias.clone();
    let bounds = app
        .detail
        .as_ref()
        .filter(|d| d.alias == alias)
        .map(|d| d.origin.clone())
        .unwrap_or_default();
    let open = |id: &'static str| {
        let alias = alias.clone();
        let bounds = bounds.clone();
        div().id(id).cursor_pointer().on_click(cx.listener(
            move |app, event: &ClickEvent, window, cx| {
                if !event.is_right_click() && !event.is_middle_click() {
                    app.open_detail(alias.clone(), bounds.clone(), window, cx);
                }
            },
        ))
    };
    let name = app.layout.display_name(&host.alias);
    let menu = organize::menu(&host.alias, cx);
    let count = host.gpus.len();
    let cols = columns(count, width);
    let basis = 92. * cols as f32 + 6. * (cols - 1) as f32 + 26.;
    let model = host.gpus.first().map_or("—", |g| g.model.as_str());
    let title = open("host-title")
        .flex_1()
        .min_w_0()
        .line_height(px(17.))
        .child(
            row()
                .gap(px(8.))
                .text_size(px(13.5))
                .font_weight(FontWeight::SEMIBOLD)
                .child(status_dot(host, p))
                .child(div().truncate().child(name.to_owned())),
        )
        .when(count > 0 || name != host.alias, |title| {
            title.child(
                div()
                    .mt(px(3.))
                    .text_size(px(11.5))
                    .text_color(rgb(p.muted))
                    .truncate()
                    .child(if count == 0 {
                        host.alias.clone()
                    } else if name == host.alias {
                        format!("{model}  ×{count}")
                    } else {
                        format!("{} · {model}  ×{count}", host.alias)
                    }),
            )
        });
    let header = row()
        .gap(px(6.))
        .when(group != UNREACHABLE, |r| {
            r.child(organize::grip(&host.alias, p))
        })
        .child(title)
        .child(organize::actions(&host.alias, false, cx));
    let shown = app.motion.display(host);
    let ram = &shown.ram;
    let mine = host.gpus_used_by_login();
    let busy = host.gpus_in_use();
    let metrics = row()
        .gap(px(6.))
        .h(px(18.))
        .whitespace_nowrap()
        .overflow_hidden()
        .text_size(px(11.))
        .text_color(rgb(p.muted))
        .child("CPU")
        .child(
            div()
                .w(px(52.))
                .min_w(px(8.))
                .h(px(16.))
                .child(crate::ui::chart::chart(
                    &host.cpu_history,
                    None,
                    p.secondary,
                )),
        )
        .child(
            div()
                .font_family(MONO)
                .text_color(rgb(p.secondary))
                .child(percent(shown.cpu_percent)),
        )
        .child(div().ml(px(8.)).child("RAM"))
        .child(ram_bar(ram, 4., p).w(px(38.)).min_w(px(8.)))
        .child(
            div()
                .font_family(MONO)
                .text_color(rgb(p.secondary))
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
                            .text_color(rgb(p.mine))
                            .child(dot(p.mine))
                            .child(format!("{mine} yours")),
                    )
                })
        });
    let body = open("host-body")
        .flex()
        .flex_col()
        .gap(px(10.))
        .children(status(host, p))
        .when(host.last_seen.is_some(), |body| {
            body.child(metrics.opacity(if host.live() { 1. } else { 0.5 }))
        })
        .when(count > 0, |body| {
            body.child(
                div()
                    .opacity(if host.live() { 1. } else { 0.5 })
                    .grid()
                    .grid_cols(cols as u16)
                    .gap(px(6.))
                    .children(shown.gpus.iter().map(|gpu| cell(gpu, &host.ssh_user, p))),
            )
        });
    let card = div()
        .id(SharedString::from(alias))
        .relative()
        .child(
            canvas(move |rect, _, _| bounds.set(rect), |_, _, _, _| {})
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
        .bg(rgb(p.panel))
        .border_1()
        .border_color(rgb(p.line))
        .hover(move |card| card.border_color(rgb(p.hover)))
        .child(header)
        .child(body);
    organize::drop_target(card, group, Some(host.alias.clone()), cx).context_menu(menu)
}
