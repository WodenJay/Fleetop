use super::*;
use crate::{
    model::Snapshot,
    ui::metrics::{UserColors, memory, memory_segment, percent, ram_bar, track},
};

pub(super) fn value(text: String) -> Div {
    div()
        .font_family(MONO)
        .text_size(dp(18.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

pub(super) fn ram_panel(shown: &Snapshot, p: Colors) -> Div {
    panel(p)
        .child(label("RAM", p))
        .child(value(memory(&shown.ram)))
        .child(ram_bar(&shown.ram, 6., p))
}

pub(super) fn summary(
    host: &Snapshot,
    shown: &Snapshot,
    colors: &UserColors,
    width: f32,
    cpu: bool,
    p: Colors,
) -> Div {
    let columns = (((width + 10.) / 200.) as u16).max(1);
    let columns = if cpu {
        columns.min(5)
    } else {
        match columns {
            1 => 1,
            2 | 3 => 2,
            _ => 4,
        }
    };
    div()
        .grid()
        .grid_cols(columns)
        .gap(dp(10.))
        .when(cpu, |grid| grid.child(cpu_panel(host, shown, p)))
        .child(ram_panel(shown, p))
        .child(gpu_memory(shown, colors, p))
        .children(session_panels(host, colors, p))
}

fn cpu_panel(host: &Snapshot, shown: &Snapshot, p: Colors) -> Div {
    let load = shown.load.map_or_else(|| "—".into(), |n| format!("{n:.2}"));
    let cores = host
        .cores
        .map_or_else(String::new, |n| format!("{n} cores · "));
    panel(p)
        .child(label("CPU", p))
        .child(
            row()
                .gap(dp(10.))
                .child(value(percent(shown.cpu_percent)))
                .child(div().flex_1().h(dp(28.)).child(chart::chart(
                    &host.cpu_history,
                    None,
                    p.secondary,
                ))),
        )
        .child(
            div()
                .text_size(dp(11.5))
                .text_color(rgb(p.muted))
                .child(format!("{cores}Load {load}")),
        )
}

pub(super) fn session_panels(host: &Snapshot, colors: &UserColors, p: Colors) -> [Div; 2] {
    let uptime = panel(p)
        .child(label("UPTIME", p))
        .child(value(host.uptime_secs.map_or_else(|| "—".into(), duration)));
    let logged = panel(p)
        .child(label("LOGGED IN", p))
        .child(match &host.logged_in {
            None => div().child("—"),
            Some(users) if users.is_empty() => div().text_color(rgb(p.muted)).child("Nobody"),
            Some(users) => row()
                .flex_wrap()
                .gap(dp(4.))
                .children(users.iter().map(|name| user(name, host, colors, p))),
        });
    [uptime, logged]
}

fn gpu_memory(host: &Snapshot, colors: &UserColors, p: Colors) -> Div {
    let (sum, users) = host.device_memory();
    panel(p)
        .child(label(
            if host.vendor_labels() {
                "DEVICE MEMORY"
            } else {
                "GPU MEMORY"
            },
            p,
        ))
        .child(value(memory(&sum)))
        .child(
            track(6., p).when_some(sum.total_mib.filter(|t| *t > 0), |bar, total| {
                bar.children(users.iter().map(|(name, mib)| {
                    memory_segment(*mib as f32 / total as f32, *name, &host.ssh_user, colors, p)
                }))
            }),
        )
        .child(row().flex_wrap().gap(dp(6.)).text_size(dp(10.5)).children(
            users.into_iter().filter_map(|(name, mib)| {
                let name = name?;
                Some(
                    div()
                        .text_color(rgb(colors.color(name, &host.ssh_user, p)))
                        .child(format!("{name} {}", metrics::allocation(Some(mib)))),
                )
            }),
        ))
}
