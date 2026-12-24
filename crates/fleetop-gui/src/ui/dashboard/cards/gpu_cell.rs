use gpui_kit::{prelude::*, *};

use crate::ui::dp;
use crate::ui::metrics::{memory, memory_segment, percent, segment, track};
use crate::{
    model::{Allocation, Occupancy},
    ui::{Colors, MONO, dot, motion::GpuDisplay, row},
};

const CELL_GAP: f32 = 5.;
const CHIP_HEIGHT: f32 = 18.;

fn chip_frame(mine: bool) -> Div {
    row()
        .h(dp(CHIP_HEIGHT))
        .max_w_full()
        .when(mine, |c| c.flex_shrink_0())
}

fn chip(owner: &Allocation, view: &GpuDisplay<'_>, p: Colors) -> Div {
    let mine = owner.user == view.host.ssh_user;
    let tint = view.users.color(&owner.user, &view.host.ssh_user, p);
    chip_frame(mine)
        .px(dp(5.))
        .gap(dp(4.))
        .rounded_full()
        .bg(rgb(if mine { p.mine } else { p.highlight }))
        .text_color(rgb(if mine { p.ink } else { tint }))
        .when(!mine, |c| c.child(dot(tint)))
        .child(div().truncate().child(if mine {
            "You".into()
        } else {
            owner.user.clone()
        }))
}

fn usage(view: &GpuDisplay<'_>, p: Colors) -> Div {
    let gpu = view.frame;
    let idle = view.occupancy == Occupancy::Free;
    row()
        .justify_between()
        .when(view.host.vendor_labels(), |r| r.flex_wrap())
        .line_height(dp(15.))
        .font_family(MONO)
        .font_weight(FontWeight::SEMIBOLD)
        .child(div().text_size(dp(10.)).text_color(rgb(p.muted)).child(
            if view.host.vendor_labels() {
                gpu.index.clone()
            } else {
                format!("GPU {}", gpu.index)
            },
        ))
        .child(
            div()
                .text_size(dp(15.))
                .when(idle, |t| t.text_color(rgb(p.muted)))
                .child(percent(gpu.utilization)),
        )
}

fn owners(view: &GpuDisplay<'_>, p: Colors) -> Div {
    row()
        .flex_wrap()
        .min_h(dp(CHIP_HEIGHT))
        .gap(dp(3.))
        .text_size(dp(10.5))
        .font_weight(FontWeight::MEDIUM)
        .when_some(view.fallback, |r, label| {
            r.text_color(rgb(p.muted)).child(label)
        })
}

fn frame() -> Div {
    div()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(dp(CELL_GAP))
        .p(dp(7.))
        .border_1()
}

fn mig(p: Colors) -> Div {
    div()
        .text_size(dp(10.))
        .text_color(rgb(p.secondary))
        .child("MIG Enabled")
}

#[derive(Default)]
pub(super) struct Measurements {
    chips: std::collections::HashMap<Option<String>, Pixels>,
    readings: Option<Pixels>,
    readings_without_usage: Option<Pixels>,
}

impl Measurements {
    // Keep flex wrapping in GPUI, but give it only the footprint of each chip.
    // Text is measured once per distinct label in this frame, before truncation.
    pub(super) fn measure_cell(
        &mut self,
        view: GpuDisplay<'_>,
        wrap_usage: bool,
        p: Colors,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        let chips = owners(&view, p).children(view.owners.iter().map(|owner| {
            let mine = owner.user == view.host.ssh_user;
            let key = (!mine).then(|| owner.user.clone());
            let width = *self.chips.entry(key).or_insert_with(|| {
                owners(&view, p)
                    .child(chip(owner, &view, p))
                    .into_any_element()
                    .layout_as_root(
                        size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                        window,
                        cx,
                    )
                    .width
            });
            chip_frame(mine).w(width)
        }));
        // Measure the real text and tracks once, including the gap to the chips.
        // GPUI rounds text and element heights differently at fractional DPI.
        let cached = if wrap_usage {
            &mut self.readings_without_usage
        } else {
            &mut self.readings
        };
        let fixed = *cached.get_or_insert_with(|| {
            let column = div().flex().flex_col().gap(dp(CELL_GAP));
            readings(column, &view, p, !wrap_usage)
                .child(div().h_0())
                .into_any_element()
                .layout_as_root(
                    size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                    window,
                    cx,
                )
                .height
        });
        frame()
            .when(wrap_usage, |cell| cell.child(usage(&view, p)))
            .child(chips.mt(fixed))
            .when(view.frame.mig_enabled, |cell| cell.child(mig(p)))
    }
}

pub(super) fn cell(view: GpuDisplay<'_>, p: Colors) -> Div {
    let mine = view.mine;
    let idle = view.occupancy == Occupancy::Free;
    let chips = owners(&view, p).children(view.owners.iter().map(|owner| chip(owner, &view, p)));
    let cell = frame()
        .rounded(dp(9.))
        .bg(rgb(p.raised))
        .border_color(rgb(p.line))
        .when(idle, |c| c.border_dashed().bg(rgb(p.panel)))
        .when(mine, |c| c.bg(rgb(p.highlight)).border_color(rgb(p.mine)));
    let cell = cell.when(
        view.host.vendor_labels() || crate::ui::mixed_models(view.host),
        |cell| {
            cell.child(
                div()
                    .truncate()
                    .text_size(dp(11.))
                    .child(view.frame.model.clone()),
            )
            .child(
                div()
                    .text_size(dp(10.))
                    .text_color(rgb(p.muted))
                    .child(crate::ui::activity(view.frame.id.vendor)),
            )
        },
    );
    readings(cell, &view, p, true)
        .child(chips)
        .when(view.frame.mig_enabled, |cell| cell.child(mig(p)))
}

fn readings(column: Div, view: &GpuDisplay<'_>, p: Colors, include_usage: bool) -> Div {
    let gpu = view.frame;
    let login = &view.host.ssh_user;
    let accent = view.tint(p);
    column
        .when(include_usage, |cell| cell.child(usage(view, p)))
        .child(track(4., p).when_some(gpu.utilization, |bar, value| {
            bar.child(segment(value as f32 / 100., accent))
        }))
        .child(
            div()
                .font_family(MONO)
                .text_size(dp(10.5))
                .line_height(dp(11.))
                .text_color(rgb(p.secondary))
                .whitespace_nowrap()
                .child(memory(&gpu.memory)),
        )
        .child(
            track(6., p).when_some(gpu.memory.total_mib.filter(|t| *t > 0), |bar, total| {
                bar.children(gpu.memory_by_user().map(|(name, mib)| {
                    memory_segment(mib as f32 / total as f32, name, login, view.users, p)
                }))
            }),
        )
}
