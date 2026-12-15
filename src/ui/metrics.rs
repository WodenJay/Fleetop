use super::{Colors, row};
use crate::model::{Gpu, Memory};
use gpui_kit::{prelude::*, *};

pub(super) fn percent(value: Option<u8>) -> String {
    value.map_or_else(|| "—".into(), |n| format!("{n}%"))
}

pub(super) fn memory(memory: &Memory) -> String {
    let gb =
        |mib: Option<u64>| mib.map_or_else(|| "—".into(), |n| format!("{:.0}", n as f64 / 1024.));
    format!("{}/{} GB", gb(memory.used_mib), gb(memory.total_mib))
}

pub(super) fn track(height: f32, p: Colors) -> Div {
    row()
        .h(px(height))
        .rounded_full()
        .overflow_hidden()
        .bg(rgb(p.line))
}

pub(super) fn segment(fraction: f32, color: u32) -> Div {
    div()
        .h_full()
        .w(relative(fraction.clamp(0., 1.)))
        .bg(rgb(color))
}

pub(super) fn ram_bar(ram: &Memory, height: f32, p: Colors) -> Div {
    track(height, p).when_some(ram.used_mib.zip(ram.total_mib), |bar, (used, total)| {
        bar.child(segment(used as f32 / total.max(1) as f32, p.secondary))
    })
}

pub(super) fn color(user: &str, login: &str, p: Colors) -> u32 {
    if user == login {
        return p.mine;
    }
    let hash = user
        .bytes()
        .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b.into()));
    p.users[hash as usize % p.users.len()]
}

pub(super) fn owner_tint(gpu: &Gpu, login: &str, p: Colors) -> u32 {
    if gpu.used_by(login) {
        return p.mine;
    }
    gpu.allocations
        .as_deref()
        .and_then(|owners| owners.first())
        .map_or(p.muted, |a| color(&a.user, login, p))
}

pub(super) fn memory_segment(fraction: f32, name: Option<&str>, login: &str, p: Colors) -> Div {
    let tint = name.map_or(p.muted, |name| color(name, login, p));
    segment(fraction, tint).when(name == Some(login), |bar| {
        bar.child(
            div()
                .size_full()
                .bg(pattern_slash(rgba(p.panel << 8 | 0x70), 2.5, 5.)),
        )
    })
}
