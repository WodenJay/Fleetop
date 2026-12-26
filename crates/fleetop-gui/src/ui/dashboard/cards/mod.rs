mod gpu_cell;
mod host_card;
mod layout;
mod overview;

pub(super) use overview::ring;

use gpui_kit::{prelude::*, *};

use self::{
    host_card::{CARD_GAP, CARD_LINE, CARD_PADDING, card, grid, sizing, subtitle},
    layout::{HeightKey, columns, height_key},
};
use crate::{
    app::Fleetop,
    model::Snapshot,
    settings::Mode,
    ui::{dp, palette, status},
};
use std::collections::HashMap;

enum Placement {
    Natural,
    /// The part of a virtual slot that hosts with the same `HeightKey` share.
    /// `Cards::slot` adds the omitted status and grid back at the slot's width.
    Measure {
        status: bool,
        grid: bool,
    },
    Slot,
    Floating,
}

/// Lays out the host cards of one dashboard frame.
pub(super) struct Cards {
    width: f32,
    eager: bool,
    heights: HashMap<HeightKey, Pixels>,
    cells: gpu_cell::Measurements,
}

impl Cards {
    pub(super) fn new(width: f32, overview_columns: u16, app: &Fleetop) -> Self {
        // Short overview grids usually fit entirely. Avoid measuring an extra
        // card and running a separate layout pass for each visible host.
        let eager = app.layout.mode == Mode::Overview
            && app
                .sessions
                .sections()
                .iter()
                .filter(|s| !s.hosts.is_empty())
                .count()
                == 1
            && app.aliases.len() <= 2 * usize::from(overview_columns);
        Self {
            width,
            eager,
            heights: HashMap::default(),
            cells: Default::default(),
        }
    }

    pub(super) fn card(
        &mut self,
        host: &Snapshot,
        focus: &FocusHandle,
        app: &Fleetop,
        window: &mut Window,
        cx: &mut Context<Fleetop>,
    ) -> AnyElement {
        // Vendor groups and partial failures have independent wrapping rows.
        if app.layout.cpu_view()
            || self.eager
            || app.filters.criteria.active()
            || (app.layout.mode == Mode::Cards && crate::ui::mixed_models(host))
            || host.vendor_labels()
            || !host.vendor_errors.is_empty()
            || (app.layout.mode == Mode::Overview && !host.live() && host.last_seen.is_some())
            || focus.contains_focused(window, cx)
        {
            card(host, self.width, Placement::Natural, app, cx).into_any_element()
        } else {
            self.slot(host, app, window, cx)
        }
    }

    // Let GPUI wrap and stretch every slot. Only build its controls once the
    // scroll, fold and glide offsets are known, before hit testing this frame.
    fn slot(
        &mut self,
        host: &Snapshot,
        app: &Fleetop,
        window: &mut Window,
        cx: &mut Context<Fleetop>,
    ) -> AnyElement {
        let width = self.width;
        let count = host.gpus.len();
        let subtitle = subtitle(host, app.layout.display_name(&host.alias));
        let key = height_key(host, width, app.layout.mode, subtitle);
        let entity = cx.entity();
        let alias = host.alias.clone();
        let detail = app.overlays.detail().is_some_and(|d| d.alias == alias);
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
                .child(overview::measure_message(host, palette(cx)))
                .child(slot.absolute().inset_0())
                .into_any_element();
        }
        let separate_status = key.separate_status();
        let variable_grid = key.separate_grid();
        let index = self.heights.len();
        let height = *self.heights.entry(key).or_insert_with(|| {
            let placement = Placement::Measure {
                status: !separate_status,
                grid: variable_grid.is_none(),
            };
            div()
                .id(("measure-card", index))
                .w(dp(width))
                .text_size(dp(13.))
                .child(card(host, width, placement, app, cx))
                .into_any_element()
                .layout_as_root(
                    size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                    window,
                    cx,
                )
                .height
        });
        if app.layout.mode == Mode::Overview {
            return slot.min_h(height).min_w_0().into_any_element();
        }
        let p = palette(cx);
        let message = if separate_status {
            status(host, p)
        } else {
            None
        };
        if variable_grid.is_none() && message.is_none() {
            return sizing(slot.min_h(height), count, width).into_any_element();
        }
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
        sizing(frame, count, width).into_any_element()
    }
}

fn rows<'a>(
    host: &'a Snapshot,
    app: &'a Fleetop,
) -> impl Iterator<Item = crate::ui::motion::GpuDisplay<'a>> {
    let selection = app
        .filters
        .criteria
        .devices
        .on(host, app.layout.display_name(&host.alias));
    app.motion
        .gpus(host)
        .filter(move |view| selection.device(view.observed))
}

fn groups(
    host: &Snapshot,
    app: &Fleetop,
    render: impl Fn(crate::ui::motion::GpuDisplay) -> AnyElement,
    overview: bool,
) -> Div {
    let totals = fleetop_core::summary::filtered_totals(
        std::iter::once(host),
        &app.filters.criteria.devices,
    );
    div()
        .flex()
        .flex_wrap()
        .gap(dp(if overview { 3. } else { 10. }))
        .children(totals.vendors.into_iter().map(|(vendor, c)| {
            let label = if host.live() {
                crate::ui::summary(c, vendor)
            } else {
                format!("{} ×{} · stale", vendor.label(), c.devices)
            };
            let items = rows(host, app)
                .filter(|g| g.frame.id.vendor == vendor)
                .map(&render);
            let devices = if overview {
                div()
                    .grid()
                    .grid_cols(overview::GPU_COLUMNS)
                    .children(items)
            } else {
                div()
                    .flex()
                    .flex_wrap()
                    .gap(dp(6.))
                    .children(items.map(|item| {
                        div()
                            .flex_grow(1.)
                            .min_w_0()
                            .flex_basis(dp(110.))
                            .child(item)
                    }))
            };
            div()
                .flex_grow(1.)
                .min_w_0()
                .flex_basis(if overview {
                    relative(1.)
                } else {
                    dp(230.).into()
                })
                .child(
                    div()
                        .text_size(dp(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .child(label),
                )
                .child(devices)
        }))
}

pub(super) fn floating(
    host: &Snapshot,
    width: f32,
    app: &Fleetop,
    cx: &Context<Fleetop>,
) -> AnyElement {
    card(host, width, Placement::Floating, app, cx).into_any_element()
}
