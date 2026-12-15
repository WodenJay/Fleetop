use gpui_kit::{prelude::*, *};

use super::host_card::{memory, percent, segment, track};
use crate::{
    model::{Allocation, Gpu},
    ui::{Colors, MONO, dot, row},
};

pub(in crate::ui) fn color(user: &str, login: &str, p: Colors) -> u32 {
    if user == login {
        return p.mine;
    }
    let hash = user
        .bytes()
        .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b.into()));
    p.users[hash as usize % p.users.len()]
}

pub(in crate::ui) fn memory_segment(
    fraction: f32,
    name: Option<&str>,
    login: &str,
    p: Colors,
) -> Div {
    let tint = name.map_or(p.muted, |name| color(name, login, p));
    segment(fraction, tint).when(name == Some(login), |bar| {
        bar.child(
            div()
                .size_full()
                .bg(pattern_slash(rgba(p.panel << 8 | 0x70), 2.5, 5.)),
        )
    })
}

fn chip(owner: &Allocation, login: &str, p: Colors) -> Div {
    let mine = owner.user == login;
    let tint = color(&owner.user, login, p);
    row()
        .h(px(18.))
        .px(px(5.))
        .gap(px(4.))
        .rounded_full()
        .max_w_full()
        .when(mine, |c| c.flex_shrink_0())
        .bg(rgb(if mine { p.mine } else { p.line }))
        .text_color(rgb(if mine { p.ink } else { tint }))
        .when(!mine, |c| c.child(dot(tint)))
        .child(div().truncate().child(if mine {
            "You".into()
        } else {
            owner.user.clone()
        }))
}

pub(super) fn cell(gpu: &Gpu, login: &str, p: Colors) -> Div {
    let owners = gpu.allocations.as_deref().unwrap_or_default();
    let mine = gpu.used_by(login);
    let idle = gpu.idle();
    let unknown = gpu.memory_by_user().any(|(name, _)| name.is_none());
    let accent = if mine {
        p.mine
    } else {
        owners.first().map_or(p.muted, |a| color(&a.user, login, p))
    };
    let usage = row()
        .justify_between()
        .line_height(px(15.))
        .font_family(MONO)
        .font_weight(FontWeight::SEMIBOLD)
        .child(
            div()
                .text_size(px(10.))
                .text_color(rgb(p.muted))
                .child(format!("GPU {}", gpu.index)),
        )
        .child(
            div()
                .text_size(px(15.))
                .when(idle, |t| t.text_color(rgb(p.muted)))
                .child(percent(gpu.utilization)),
        );
    let chips = row()
        .flex_wrap()
        .min_h(px(18.))
        .gap(px(3.))
        .text_size(px(10.5))
        .font_weight(FontWeight::MEDIUM)
        .when(owners.is_empty() && (idle || !unknown), |r| {
            r.text_color(rgb(p.muted))
                .child(if idle { "Idle" } else { "—" })
        })
        .children(owners.iter().map(|owner| chip(owner, login, p)))
        .when(unknown, |r| {
            r.child(
                div()
                    .flex_shrink_0()
                    .text_color(rgb(p.muted))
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
        .bg(rgb(p.raised))
        .border_1()
        .border_color(rgb(p.line))
        .when(idle, |c| c.border_dashed().bg(rgb(p.panel)))
        .when(mine, |c| c.bg(rgb(p.highlight)).border_color(rgb(p.mine)))
        .child(usage)
        .child(track(4., p).when_some(gpu.utilization, |bar, value| {
            bar.child(segment(value as f32 / 100., accent))
        }))
        .child(
            div()
                .font_family(MONO)
                .text_size(px(10.5))
                .line_height(px(11.))
                .text_color(rgb(p.secondary))
                .whitespace_nowrap()
                .child(memory(&gpu.memory)),
        )
        .child(
            track(6., p).when_some(gpu.memory.total_mib.filter(|t| *t > 0), |bar, total| {
                bar.children(
                    gpu.memory_by_user().map(|(name, mib)| {
                        memory_segment(mib as f32 / total as f32, name, login, p)
                    }),
                )
            }),
        )
        .child(chips)
        .when(gpu.mig_enabled, |cell| {
            cell.child(
                div()
                    .text_size(px(10.))
                    .text_color(rgb(p.secondary))
                    .child("MIG Enabled"),
            )
        })
}
