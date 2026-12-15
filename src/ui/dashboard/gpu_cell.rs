use gpui_kit::{prelude::*, *};

use super::host_card::{memory, percent, segment, track};
use crate::{
    model::{Allocation, Gpu},
    ui::{LINE, MINE, MONO, MUTED, PANEL, SECONDARY, dot, row},
};

pub(in crate::ui) fn color(user: &str, login: &str) -> u32 {
    if user == login {
        return MINE;
    }
    const PALETTE: [u32; 7] = [
        0x61c6b3, 0xf2ae78, 0xe497c4, 0xc0cc73, 0x75bceb, 0xcd98ed, 0xf39490,
    ];
    let hash = user
        .bytes()
        .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b.into()));
    PALETTE[hash as usize % PALETTE.len()]
}

fn chip(owner: &Allocation, login: &str) -> Div {
    let mine = owner.user == login;
    let tint = color(&owner.user, login);
    row()
        .h(px(18.))
        .px(px(5.))
        .gap(px(4.))
        .rounded_full()
        .min_w_0()
        .bg(rgb(if mine { MINE } else { LINE }))
        .text_color(rgb(if mine { 0x0d0e1a } else { tint }))
        .when(!mine, |c| c.child(dot(tint)))
        .child(div().truncate().child(if mine {
            "You".into()
        } else {
            owner.user.clone()
        }))
}

pub(super) fn cell(gpu: &Gpu, login: &str) -> Div {
    let owners = gpu.allocations.as_deref().unwrap_or_default();
    let mine = gpu.used_by(login);
    let idle = gpu.idle();
    let unknown = gpu.memory_by_user().any(|(name, _)| name.is_none());
    let accent = if mine {
        MINE
    } else {
        owners.first().map_or(MUTED, |a| color(&a.user, login))
    };
    let usage = row()
        .justify_between()
        .line_height(px(15.))
        .font_family(MONO)
        .font_weight(FontWeight::SEMIBOLD)
        .child(
            div()
                .text_size(px(10.))
                .text_color(rgb(MUTED))
                .child(format!("GPU {}", gpu.index)),
        )
        .child(
            div()
                .text_size(px(15.))
                .when(idle, |t| t.text_color(rgb(MUTED)))
                .child(percent(gpu.utilization)),
        );
    let chips = row()
        .h(px(18.))
        .gap(px(3.))
        .text_size(px(10.5))
        .font_weight(FontWeight::MEDIUM)
        .when(owners.is_empty() && (idle || !unknown), |r| {
            r.text_color(rgb(MUTED))
                .child(if idle { "Idle" } else { "—" })
        })
        .children(owners.iter().map(|owner| chip(owner, login)))
        .when(unknown, |r| {
            r.child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(MUTED))
                    .child("Unknown"),
            )
        });
    div()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(5.))
        .p(px(7.))
        .rounded(px(9.))
        .bg(rgb(0x181a1f))
        .border_1()
        .border_color(rgb(LINE))
        .when(idle, |c| c.border_dashed().bg(rgb(PANEL)))
        .when(mine, |c| c.bg(rgb(0x232537)).border_color(rgb(0x626897)))
        .child(usage)
        .child(track(4.).when_some(gpu.utilization, |bar, value| {
            bar.child(segment(value as f32 / 100., accent))
        }))
        .child(
            div()
                .font_family(MONO)
                .text_size(px(10.5))
                .line_height(px(11.))
                .text_color(rgb(SECONDARY))
                .whitespace_nowrap()
                .child(memory(&gpu.memory)),
        )
        .child(
            track(6.).when_some(gpu.memory.total_mib.filter(|t| *t > 0), |bar, total| {
                bar.children(gpu.memory_by_user().map(|(name, mib)| {
                    segment(
                        mib as f32 / total as f32,
                        name.map_or(MUTED, |name| color(name, login)),
                    )
                }))
            }),
        )
        .child(chips)
        .when(gpu.mig_enabled, |cell| {
            cell.child(
                div()
                    .text_size(px(10.))
                    .text_color(rgb(SECONDARY))
                    .child("MIG Enabled"),
            )
        })
}
