use gpui_kit::{component::menu::ContextMenuExt, prelude::*, *};

use super::{
    dp,
    gpu_cell::{self, cell},
    layout::{HeightKey, basis, columns, height_key},
    organize,
};
use crate::{
    app::Fleetop,
    model::Snapshot,
    ui::metrics::{memory, percent, ram_bar},
    ui::{MONO, dot, palette, row, status, status_dot},
};

const CARD_GAP: f32 = 10.;
const CARD_PADDING: f32 = 12.;
const CARD_LINE: f32 = 16.;

pub(super) enum Placement {
    Natural,
    Measure(HeightKey),
    Slot,
    Floating,
}

fn subtitle(host: &Snapshot, name: &str) -> bool {
    !host.gpus.is_empty() || name != host.alias
}

fn grid(cols: usize) -> Div {
    div().grid().grid_cols(cols as u16).gap(dp(6.))
}

fn sizing<T: Styled>(item: T, count: usize, width: f32) -> T {
    let basis = basis(count, width);
    item.flex_grow(count as f32)
        .flex_basis(dp(basis))
        .min_w(dp(width.min(272.)))
        .max_w(dp((basis * 1.4).max(272.)))
}

#[derive(Default)]
pub(super) struct Heights {
    cards: std::collections::HashMap<HeightKey, Pixels>,
    cells: gpu_cell::Measurements,
}

impl Heights {
    // Let GPUI wrap and stretch every slot. Only build its controls once the
    // scroll, fold and glide offsets are known, before hit testing this frame.
    pub(super) fn slot(
        &mut self,
        host: &Snapshot,
        width: f32,
        app: &Fleetop,
        window: &mut Window,
        cx: &mut Context<Fleetop>,
    ) -> AnyElement {
        let overview = app.layout.mode == crate::settings::Mode::Overview;
        let count = host.gpus.len();
        let subtitle = subtitle(host, app.layout.display_name(&host.alias));
        let key = height_key(host, width, app.layout.mode, subtitle);
        let entity = cx.entity();
        let alias = host.alias.clone();
        let detail = app.detail.as_ref().is_some_and(|d| d.alias == alias);
        let slot = canvas(
            move |bounds, window, cx| {
                if !detail && !window.content_mask().bounds.intersects(&bounds) {
                    return None;
                }
                let mut child = entity.update(cx, |app, cx| {
                    let host = super::find_host(app.sessions.sections(), &alias)?;
                    Some(card(host, width, Placement::Slot, app, cx).into_any_element())
                })?;
                child.prepaint_as_root(
                    bounds.origin,
                    bounds.size.map(AvailableSpace::Definite),
                    window,
                    cx,
                );
                Some(child)
            },
            |_, child, window, cx| {
                if let Some(mut child) = child {
                    child.paint(window, cx);
                }
            },
        );
        if key == HeightKey::OverviewMessage {
            return div()
                .relative()
                .min_w_0()
                .child(super::overview::measure_message(host, palette(cx)))
                .child(slot.absolute().inset_0())
                .into_any_element();
        }
        let index = self.cards.len();
        let height = *self.cards.entry(key).or_insert_with(|| {
            div()
                .id(("measure-card", index))
                .w(dp(width))
                .text_size(dp(13.))
                .child(card(host, width, Placement::Measure(key), app, cx))
                .into_any_element()
                .layout_as_root(
                    size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                    window,
                    cx,
                )
                .height
        });
        if overview {
            return slot.min_h(height).min_w_0().into_any_element();
        }
        let p = palette(cx);
        let message = if key.separate_status() {
            status(host, p)
        } else {
            None
        };
        let variable_grid = key.separate_grid();
        if variable_grid.is_some() || message.is_some() {
            // The cached frame already includes the gap between header and body.
            // Only a nonempty metrics row needs another gap before the next item.
            let gap = if host.last_seen.is_some() {
                dp(CARD_GAP)
            } else {
                dp(0.)
            };
            let measure = div()
                .invisible()
                .border_l_1()
                .border_r_1()
                .px(dp(CARD_PADDING))
                .pt(height + window.pixel_snap(gap.to_pixels(window.rem_size())))
                .flex()
                .flex_col()
                .gap(dp(CARD_GAP))
                .line_height(dp(CARD_LINE))
                .children(message)
                .when_some(variable_grid, |body, wrap| {
                    body.child(
                        grid(columns(count, width)).children(
                            app.motion
                                .gpus(host)
                                .map(|gpu| self.cells.measure_cell(gpu, wrap, p, window, cx)),
                        ),
                    )
                });
            let frame = div()
                .relative()
                .child(measure)
                .child(slot.absolute().inset_0());
            return sizing(frame, count, width).into_any_element();
        }
        sizing(slot.min_h(height), count, width).into_any_element()
    }
}

pub(super) fn card(
    host: &Snapshot,
    width: f32,
    placement: Placement,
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
    let measure = bounds.clone();
    let card = div()
        .id(SharedString::from(alias.clone()))
        .relative()
        .child(
            canvas(move |rect, _, _| measure.set(rect), |_, _, _, _| {})
                .absolute()
                .inset_0(),
        )
        .bg(rgb(p.panel))
        .border_1()
        .border_color(rgb(p.line))
        .hover(move |card| card.border_color(rgb(p.hover)));
    let grab = bounds.clone();
    let key = alias.clone();
    let draggable = host.failure.is_none() && !matches!(placement, Placement::Floating);
    let fill = matches!(placement, Placement::Slot | Placement::Floating);
    let card = card
        .cursor_pointer()
        .capture_any_mouse_down(cx.listener(move |app, e: &MouseDownEvent, _, cx| {
            app.motion.reorder.press(
                &key,
                e.position,
                grab.get(),
                draggable
                    && e.button == MouseButton::Left
                    && app.search.read(cx).value().is_empty(),
            );
        }))
        .on_click(cx.listener(move |app, event: &ClickEvent, window, cx| {
            if app.motion.reorder.accepts_click()
                && !event.is_right_click()
                && !event.is_middle_click()
            {
                app.open_detail(alias.clone(), bounds.clone(), window, cx);
            }
        }));
    let name = app.layout.display_name(&host.alias);
    let menu = organize::menu(&host.alias, cx);
    if app.layout.mode == crate::settings::Mode::Overview {
        return super::overview::card(card, host, app, cx)
            .when(fill, |c| c.size_full())
            .context_menu(menu)
            .into_any_element();
    }
    let count = host.gpus.len();
    let cols = columns(count, width);
    let model = host.gpus.first().map_or("—", |g| g.model.as_str());
    let title = div()
        .id("host-title")
        .flex_1()
        .min_w_0()
        .line_height(dp(17.))
        .child(
            row()
                .gap(dp(8.))
                .text_size(dp(13.5))
                .font_weight(FontWeight::SEMIBOLD)
                .child(status_dot(host, p))
                .child(div().truncate().child(name.to_owned())),
        )
        .when(subtitle(host, name), |title| {
            title.child(
                div()
                    .mt(dp(3.))
                    .text_size(dp(11.5))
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
        .gap(dp(6.))
        .child(title)
        .child(organize::actions(&host.alias, false, cx));
    let shown = app.motion.display(host);
    let ram = &shown.ram;
    let mine = host.gpus_used_by_login();
    let busy = host.gpus_in_use();
    let metrics = row()
        .gap(dp(6.))
        .h(dp(18.))
        .whitespace_nowrap()
        .overflow_hidden()
        .text_size(dp(11.))
        .text_color(rgb(p.muted))
        .child("CPU")
        .child(
            div()
                .w(dp(52.))
                .min_w(dp(8.))
                .h(dp(16.))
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
        .child(div().ml(dp(8.)).child("RAM"))
        .child(ram_bar(ram, 4., p).w(dp(38.)).min_w(dp(8.)))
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
                        .ml(dp(8.))
                        .font_family(MONO)
                        .child(format!("{busy}/{count} in use")),
                )
                .when(mine > 0, |r| {
                    r.child(
                        row()
                            .gap(dp(4.))
                            .text_color(rgb(p.mine))
                            .child(dot(p.mine))
                            .child(format!("{mine} yours")),
                    )
                })
        });
    let body = div()
        .id("host-body")
        .flex()
        .flex_col()
        .gap(dp(CARD_GAP))
        .when(
            !matches!(placement, Placement::Measure(key) if key.separate_status()),
            |body| body.children(status(host, p)),
        )
        .when(host.last_seen.is_some(), |body| {
            body.child(metrics.opacity(if host.live() { 1. } else { 0.5 }))
        })
        .when(
            count > 0
                && !matches!(placement, Placement::Measure(key) if key.separate_grid().is_some()),
            |body| {
                body.child(
                    grid(cols)
                        .opacity(if host.live() { 1. } else { 0.5 })
                        .children(app.motion.gpus(host).map(|gpu| cell(gpu, p))),
                )
            },
        );
    let card = card
        .flex()
        .flex_col()
        .when(!fill, |c| sizing(c, count, width))
        .line_height(dp(CARD_LINE))
        .gap(dp(CARD_GAP))
        .p(dp(CARD_PADDING))
        .rounded(dp(14.))
        .child(header)
        .child(body);
    card.when(fill, |c| c.size_full().flex_none().max_w_full())
        .context_menu(menu)
        .into_any_element()
}
