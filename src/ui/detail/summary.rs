use super::*;
use crate::{
    model::{Memory, Snapshot},
    ui::dashboard::{memory, percent, segment, track},
};
use std::collections::BTreeMap;

fn value(text: String) -> Div {
    div()
        .font_family(MONO)
        .text_size(px(18.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

pub(super) fn summary(host: &Snapshot, width: f32) -> Div {
    let load = host.load.map_or_else(|| "—".into(), |n| format!("{n:.2}"));
    let cores = host
        .cores
        .map_or_else(String::new, |n| format!("{n} cores · "));
    let cpu = panel()
        .child(label("CPU"))
        .child(
            row()
                .gap(px(10.))
                .child(value(percent(host.cpu_percent)))
                .child(div().flex_1().h(px(28.)).child(chart::chart(
                    &host.cpu_history,
                    None,
                    SECONDARY,
                ))),
        )
        .child(
            div()
                .text_size(px(11.5))
                .text_color(rgb(MUTED))
                .child(format!("{cores}Load {load}")),
        );
    let ram = panel()
        .child(label("RAM"))
        .child(value(memory(&host.ram)))
        .child(track(6.).when_some(
            host.ram.used_mib.zip(host.ram.total_mib),
            |bar, (used, total)| bar.child(segment(used as f32 / total.max(1) as f32, SECONDARY)),
        ));
    let uptime = panel()
        .child(label("UPTIME"))
        .child(value(host.uptime_secs.map_or_else(|| "—".into(), duration)));
    let logged = panel()
        .child(label("LOGGED IN"))
        .child(match &host.logged_in {
            None => div().child("—"),
            Some(users) if users.is_empty() => div().text_color(rgb(MUTED)).child("Nobody"),
            Some(users) => row()
                .flex_wrap()
                .gap(px(4.))
                .children(users.iter().map(|name| user(name, &host.ssh_user))),
        });
    div()
        .grid()
        .grid_cols((((width + 10.) / 200.) as u16).min(5))
        .gap(px(10.))
        .children([cpu, ram, gpu_memory(host), uptime, logged])
}

fn gpu_memory(host: &Snapshot) -> Div {
    let sum = if host.gpus.is_empty() {
        Memory::default()
    } else {
        Memory {
            used_mib: host.gpus.iter().map(|gpu| gpu.memory.used_mib).sum(),
            total_mib: host.gpus.iter().map(|gpu| gpu.memory.total_mib).sum(),
        }
    };
    let mut users = BTreeMap::<&str, u64>::new();
    for gpu in &host.gpus {
        let mut remaining = gpu.memory.used_mib;
        for owner in gpu.allocations.iter().flatten() {
            *users.entry(&owner.user).or_default() += owner.mib;
            remaining = remaining.map(|m| m.saturating_sub(owner.mib));
        }
        if let Some(mib) = remaining.filter(|m| *m > 0) {
            *users.entry("Unknown").or_default() += mib;
        }
    }
    let tint = |name: &str| {
        if name == "Unknown" {
            MUTED
        } else {
            color(name, &host.ssh_user)
        }
    };
    panel()
        .child(label("GPU MEMORY"))
        .child(value(memory(&sum)))
        .child(
            track(6.).when_some(sum.total_mib.filter(|t| *t > 0), |bar, total| {
                bar.children(
                    users
                        .iter()
                        .map(|(name, mib)| segment(*mib as f32 / total as f32, tint(name))),
                )
            }),
        )
        .child(
            row()
                .flex_wrap()
                .gap(px(6.))
                .text_size(px(10.5))
                .children(users.iter().map(|(name, mib)| {
                    div()
                        .text_color(rgb(tint(name)))
                        .child(format!("{name} {}", gb(Some(*mib))))
                })),
        )
}
