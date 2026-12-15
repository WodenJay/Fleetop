use super::*;
use crate::{
    model::{Gpu, Snapshot},
    ui::dashboard::{memory, percent},
};

pub(super) fn devices(host: &Snapshot, width: f32, p: Colors) -> Div {
    div()
        .child(
            heading("GPUs", p)
                .child(div().w(px(14.)).h(px(2.)).bg(rgb(p.mine)))
                .child("Utilization")
                .child(
                    row()
                        .gap(px(2.))
                        .children((0..3).map(|_| div().w(px(3.)).h(px(2.)).bg(rgb(p.secondary)))),
                )
                .child("Memory")
                .child("Last 60 s"),
        )
        .when(host.gpus.is_empty(), |d| {
            d.text_color(rgb(p.muted)).child("No GPU data")
        })
        .child(
            div()
                .grid()
                .grid_cols(((width + 10.) / 300.) as u16)
                .gap(px(10.))
                .children(host.gpus.iter().map(|g| device(g, &host.ssh_user, p))),
        )
}

fn device(gpu: &Gpu, login: &str, p: Colors) -> Div {
    let owners = gpu.allocations.as_deref().unwrap_or_default();
    let mine = gpu.used_by(login);
    let tint = if mine {
        p.mine
    } else {
        owners.first().map_or(p.muted, |a| color(&a.user, login, p))
    };
    let title = row()
        .gap(px(6.))
        .min_h(px(20.))
        .child(div().font_family(MONO).child(format!("GPU {}", gpu.index)))
        .when(gpu.mig_enabled, |row| row.child(label("MIG Enabled", p)))
        .child(
            row()
                .flex_1()
                .min_w_0()
                .flex_wrap()
                .gap(px(4.))
                .when(gpu.idle(), |d| d.text_color(rgb(p.muted)).child("Idle"))
                .children(owners.iter().map(|a| user(&a.user, login, p)))
                .when(gpu.memory_by_user().any(|(name, _)| name.is_none()), |r| {
                    r.child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(p.muted))
                            .child("Unknown"),
                    )
                }),
        )
        .child(
            div()
                .font_family(MONO)
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(17.))
                .child(percent(gpu.utilization)),
        );
    let power = gpu.power_w.map(|w| match gpu.power_limit_w {
        Some(limit) => format!("{w:.0}/{limit:.0} W"),
        None => format!("{w:.0} W"),
    });
    let readings = [
        ("MEMORY", Some(memory(&gpu.memory))),
        ("TEMP", gpu.temperature_c.map(|n| format!("{n}°C"))),
        ("POWER", power),
        ("FAN", Some(percent(gpu.fan_percent))),
        ("SM CLOCK", gpu.sm_clock_mhz.map(|n| format!("{n} MHz"))),
        (
            "MEM CLOCK",
            gpu.memory_clock_mhz.map(|n| format!("{n} MHz")),
        ),
    ];
    panel(p)
        .when(mine, |d| d.border_color(rgb(p.mine)).bg(rgb(p.highlight)))
        .child(title)
        .child(div().h(px(76.)).child(chart::chart(
            &gpu.utilization_history,
            Some(&gpu.memory_history),
            tint,
        )))
        .child(
            div()
                .grid()
                .grid_cols(3)
                .gap(px(6.))
                .pt(px(7.))
                .border_t_1()
                .border_color(rgb(p.line))
                .children(readings.into_iter().map(|(name, value)| {
                    div().line_height(px(15.)).child(label(name, p)).child(
                        div()
                            .font_family(MONO)
                            .text_size(px(11.5))
                            .child(value.unwrap_or_else(|| "—".into())),
                    )
                })),
        )
}
