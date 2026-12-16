use gpui_kit::{prelude::*, *};

use crate::ui::dp;
use crate::ui::metrics::{color, memory, memory_segment, percent, segment, track};
use crate::{
    model::Allocation,
    ui::{Colors, MONO, dot, motion::GpuDisplay, row},
};

const CELL_GAP: f32 = 5.;
const USAGE_LINE: f32 = 15.;
const USAGE_TRACK: f32 = 4.;
const MEMORY_LINE: f32 = 11.;
const MEMORY_TRACK: f32 = 6.;

fn chip(owner: &Allocation, login: &str, p: Colors) -> Div {
    let mine = owner.user == login;
    let tint = color(&owner.user, login, p);
    row()
        .h(dp(18.))
        .px(dp(5.))
        .gap(dp(4.))
        .rounded_full()
        .max_w_full()
        .when(mine, |c| c.flex_shrink_0())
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
    let idle = view.occupancy == crate::ui::motion::Occupancy::Free;
    row()
        .justify_between()
        .line_height(dp(USAGE_LINE))
        .font_family(MONO)
        .font_weight(FontWeight::SEMIBOLD)
        .child(
            div()
                .text_size(dp(10.))
                .text_color(rgb(p.muted))
                .child(format!("GPU {}", gpu.index)),
        )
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
        .min_h(dp(18.))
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
pub(super) struct ChipWidths(std::collections::HashMap<Option<String>, Pixels>);

impl ChipWidths {
    // Keep flex wrapping in GPUI, but give it only the footprint of each chip.
    // Text is measured once per distinct label in this frame, before truncation.
    pub(super) fn measure(
        &mut self,
        view: GpuDisplay<'_>,
        wrap_usage: bool,
        p: Colors,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        let chips = owners(&view, p).children(view.owners.iter().map(|owner| {
            let mine = owner.user == view.login;
            let key = (!mine).then(|| owner.user.clone());
            let width = *self.0.entry(key).or_insert_with(|| {
                owners(&view, p)
                    .child(chip(owner, view.login, p))
                    .into_any_element()
                    .layout_as_root(
                        size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                        window,
                        cx,
                    )
                    .width
            });
            div()
                .w(width)
                .max_w_full()
                .h(dp(18.))
                .when(mine, |c| c.flex_shrink_0())
        }));
        // GPUI snaps each track, line and gap separately before layout.
        let snap = |n| window.pixel_snap(dp(n).to_pixels(window.rem_size()));
        let mut fixed =
            snap(USAGE_TRACK) + snap(MEMORY_LINE) + snap(MEMORY_TRACK) + snap(CELL_GAP) * 3.;
        if !wrap_usage {
            fixed += snap(USAGE_LINE) + snap(CELL_GAP);
        }
        frame()
            .when(wrap_usage, |cell| cell.child(usage(&view, p)))
            .child(chips.mt(fixed))
            .when(view.frame.mig_enabled, |cell| cell.child(mig(p)))
    }
}

pub(super) fn cell(view: GpuDisplay<'_>, p: Colors) -> Div {
    let gpu = view.frame;
    let login = view.login;
    let mine = view.mine;
    let idle = view.occupancy == crate::ui::motion::Occupancy::Free;
    let accent = view.tint(p);
    let chips = owners(&view, p).children(view.owners.iter().map(|owner| chip(owner, login, p)));
    frame()
        .rounded(dp(9.))
        .bg(rgb(p.raised))
        .border_color(rgb(p.line))
        .when(idle, |c| c.border_dashed().bg(rgb(p.panel)))
        .when(mine, |c| c.bg(rgb(p.highlight)).border_color(rgb(p.mine)))
        .child(usage(&view, p))
        .child(
            track(USAGE_TRACK, p).when_some(gpu.utilization, |bar, value| {
                bar.child(segment(value as f32 / 100., accent))
            }),
        )
        .child(
            div()
                .font_family(MONO)
                .text_size(dp(10.5))
                .line_height(dp(MEMORY_LINE))
                .text_color(rgb(p.secondary))
                .whitespace_nowrap()
                .child(memory(&gpu.memory)),
        )
        .child(track(MEMORY_TRACK, p).when_some(
            gpu.memory.total_mib.filter(|t| *t > 0),
            |bar, total| {
                bar.children(
                    gpu.memory_by_user().map(|(name, mib)| {
                        memory_segment(mib as f32 / total as f32, name, login, p)
                    }),
                )
            },
        ))
        .child(chips)
        .when(gpu.mig_enabled, |cell| cell.child(mig(p)))
}
