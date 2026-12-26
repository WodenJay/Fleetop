use gpui_kit::{
    component::{Icon, IconName, menu::ContextMenuExt},
    prelude::*,
    *,
};

use super::{
    super::reorder::CardTarget,
    Placement,
    gpu_cell::cell,
    layout::{basis, columns},
};
use crate::{
    app::Fleetop,
    model::Snapshot,
    ui::metrics::{memory, percent, ram_bar},
    ui::{MONO, dot, dp, organize, palette, row, status, status_dot},
};

pub(super) const CARD_GAP: f32 = 10.;
pub(super) const CARD_PADDING: f32 = 12.;
pub(super) const CARD_LINE: f32 = 16.;

pub(super) fn subtitle(host: &Snapshot, name: &str) -> bool {
    !host.gpus.is_empty() || name != host.alias
}

pub(super) fn grid(cols: usize) -> Div {
    div().grid().grid_cols(cols as u16).gap(dp(6.))
}

pub(super) fn sizing<T: Styled>(item: T, count: usize, width: f32) -> T {
    let basis = basis(count, width);
    item.flex_grow(count as f32)
        .flex_basis(dp(basis))
        .min_w(dp(width.min(272.)))
        .max_w(dp((basis * 1.4).max(272.)))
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
        .overlays
        .detail()
        .filter(|d| d.alias == alias)
        .map(|d| d.origin.clone())
        .unwrap_or_default();
    let measure = bounds.clone();
    let selected = app.selection.contains(&alias);
    let scale = app.layout.scale.factor();
    let mut shadows = Vec::new();
    if selected {
        // With the 1px border this reads as a 2px outline.
        shadows.push(BoxShadow {
            color: rgb(p.selected).into(),
            blur_radius: px(0.),
            spread_radius: px(scale),
            offset: point(px(0.), px(0.)),
            inset: false,
        });
    }
    if let Some((_, t)) = app.note_glow().filter(|(key, _)| *key == alias) {
        shadows.push(BoxShadow {
            color: rgb(p.note).opacity(0.45 * (1. - t)).into(),
            blur_radius: px(6. * scale),
            spread_radius: px(8. * t * scale),
            offset: point(px(0.), px(0.)),
            inset: false,
        });
    }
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
        .border_color(rgb(if selected { p.selected } else { p.line }))
        .when(!selected, |card| {
            card.hover(move |card| card.border_color(rgb(p.hover)))
        })
        .when(!shadows.is_empty(), |card| card.shadow(shadows));
    let grab = bounds.clone();
    let key = alias.clone();
    let draggable = host.failure.is_none() && !matches!(placement, Placement::Floating);
    let fill = matches!(placement, Placement::Slot | Placement::Floating);
    let card = card
        .cursor_pointer()
        .capture_any_mouse_down(cx.listener(move |app, e: &MouseDownEvent, _, cx| {
            if e.button == MouseButton::Left {
                app.press_card(&key, e.position, grab.get(), draggable, cx);
            }
        }))
        .on_click(cx.listener(move |app, event, window, cx| {
            app.click_card(&alias, CardTarget::Body(bounds.clone()), event, window, cx);
        }));
    let name = app.layout.display_name(&host.alias);
    let menu = organize::menu(&host.alias, cx);
    if app.layout.cpu_view() {
        let card = crate::ui::cpu::card(card, host, app, cx).context_menu(menu);
        return with_checkbox(card, app, &host.alias, cx)
            .min_w_0()
            .when(fill, |c| c.size_full())
            .into_any_element();
    }
    if app.layout.mode == crate::settings::Mode::Overview {
        let card = super::overview::card(card, host, app, cx)
            .flex_grow(1.)
            .context_menu(menu);
        return with_checkbox(card, app, &host.alias, cx)
            .min_w_0()
            .when(fill, |c| c.size_full())
            .into_any_element();
    }
    let qualified = host.vendor_labels();
    let per_device_model = qualified || crate::ui::mixed_models(host);
    let count = super::rows(host, app).count();
    let cols = columns(count, width);
    let model = super::rows(host, app)
        .next()
        .map_or("—", |g| g.observed.model.as_str());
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
                .children(organize::alert_bell(app, &host.alias))
                .child(div().truncate().child(name.to_owned()))
                .when(app.filters.criteria.active(), |r| {
                    r.child(
                        div()
                            .flex_shrink_0()
                            .text_size(dp(11.))
                            .text_color(rgb(p.muted))
                            .child(format!("{count}/{} matched", host.gpus.len())),
                    )
                }),
        )
        .when(
            subtitle(host, name) && (!per_device_model || name != host.alias),
            |title| {
                title.child(
                    div()
                        .mt(dp(3.))
                        .text_size(dp(11.5))
                        .text_color(rgb(p.muted))
                        .truncate()
                        .child(if count == 0 || per_device_model {
                            host.alias.clone()
                        } else if name == host.alias {
                            format!("{model}  ×{count}")
                        } else {
                            format!("{} · {model}  ×{count}", host.alias)
                        }),
                )
            },
        );
    let header =
        row()
            .gap(dp(6.))
            .child(title)
            .child(organize::actions(app, &host.alias, false, cx));
    let shown = app.motion.display(host);
    let ram = &shown.ram;
    let mine = super::rows(host, app).filter(|g| g.mine).count();
    let busy = super::rows(host, app)
        .filter(|g| g.occupancy == crate::model::Occupancy::Taken)
        .count();
    let cpu = app.layout.shared.monitoring().cpu();
    let metrics =
        row()
            .gap(dp(6.))
            .h(dp(18.))
            .whitespace_nowrap()
            .overflow_hidden()
            .text_size(dp(11.))
            .text_color(rgb(p.muted))
            .when(cpu, |r| {
                r.child("CPU")
                    .child(div().w(dp(52.)).min_w(dp(8.)).h(dp(16.)).child(
                        crate::ui::chart::chart(&host.cpu_history, None, p.secondary),
                    ))
                    .child(
                        div()
                            .font_family(MONO)
                            .text_color(rgb(p.secondary))
                            .child(percent(shown.cpu_percent)),
                    )
            })
            .child(div().when(cpu, |d| d.ml(dp(8.))).child("RAM"))
            .child(
                ram_bar(ram, 4., p)
                    .w(dp(if cpu { 38. } else { 90. }))
                    .min_w(dp(8.)),
            )
            .child(
                div()
                    .font_family(MONO)
                    .text_color(rgb(p.secondary))
                    .child(memory(ram)),
            )
            .when(!qualified && cols >= 4, |r| {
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
            !matches!(placement, Placement::Measure { status: false, .. }),
            |body| body.children(status(host, p)),
        )
        .when(host.last_seen.is_some(), |body| {
            body.child(metrics.opacity(if host.live() { 1. } else { 0.5 }))
        })
        .when(
            count > 0 && !matches!(placement, Placement::Measure { grid: false, .. }),
            |body| {
                let devices = if qualified {
                    super::groups(host, app, |gpu| cell(gpu, p).into_any_element(), false)
                } else {
                    grid(cols).children(super::rows(host, app).map(|gpu| cell(gpu, p)))
                };
                body.child(devices.opacity(if host.live() { 1. } else { 0.5 }))
            },
        );
    let card = card
        .flex()
        .flex_col()
        .flex_grow(1.)
        .line_height(dp(CARD_LINE))
        .gap(dp(CARD_GAP))
        .p(dp(CARD_PADDING))
        .rounded(dp(14.))
        .child(header)
        .child(body)
        .context_menu(menu);
    with_checkbox(card, app, &host.alias, cx)
        .when(!fill, |c| sizing(c, count, width))
        .when(fill, |c| c.size_full().flex_none().max_w_full())
        .into_any_element()
}

/// The card paints its border over its children, so the corner checkbox is a sibling.
fn with_checkbox(card: impl IntoElement, app: &Fleetop, alias: &str, cx: &Context<Fleetop>) -> Div {
    div()
        .relative()
        .flex()
        .flex_col()
        .group("host-card")
        .child(card)
        .child(checkbox(app, alias, cx))
}

fn checkbox(app: &Fleetop, alias: &str, cx: &Context<Fleetop>) -> Stateful<Div> {
    let p = palette(cx);
    let checked = app.selection.contains(alias);
    let key = alias.to_owned();
    let mark = if checked { p.selected } else { p.raised };
    div()
        .id(SharedString::from(format!("select-{alias}")))
        .absolute()
        .top(dp(-10.))
        .left(dp(-10.))
        .p(dp(3.))
        .rounded(dp(8.))
        .bg(rgb(p.bg))
        .cursor_pointer()
        .when(app.selection.is_empty(), |c| {
            c.invisible().group_hover("host-card", |s| s.visible())
        })
        .on_click(cx.listener(move |app, event, window, cx| {
            cx.stop_propagation();
            app.click_card(&key, CardTarget::Checkbox, event, window, cx);
        }))
        .child(
            row()
                .size(dp(18.))
                .justify_center()
                .rounded(dp(5.))
                .border(dp(1.5))
                .border_color(rgb(if checked { p.selected } else { p.hover }))
                .bg(rgb(mark))
                .when(!checked, |b| b.hover(move |b| b.border_color(rgb(p.text))))
                .when(checked, |b| {
                    b.child(
                        Icon::new(IconName::Check)
                            .size(dp(12.))
                            .text_color(rgb(p.ink)),
                    )
                }),
        )
}
