use super::*;
use crate::{
    model::Snapshot,
    ui::{
        metrics::{memory, percent},
        motion::{GpuDisplay, Motion},
    },
};

pub(super) fn devices(host: &Snapshot, motion: &Motion, width: f32, p: Colors) -> Div {
    div()
        .child(
            heading("GPUs", p)
                .child(div().w(dp(14.)).h(dp(2.)).bg(rgb(p.mine)))
                .child("Utilization")
                .child(
                    row()
                        .gap(dp(2.))
                        .children((0..3).map(|_| div().w(dp(3.)).h(dp(2.)).bg(rgb(p.secondary)))),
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
                .gap(dp(10.))
                .children(motion.gpus(host).map(|g| device(g, p))),
        )
}

fn device(view: GpuDisplay<'_>, p: Colors) -> Div {
    let gpu = view.frame;
    let host = view.host;
    let mine = view.mine;
    let tint = view.tint(p);
    let title = row()
        .gap(dp(6.))
        .min_h(dp(20.))
        .child(div().font_family(MONO).child(format!("GPU {}", gpu.index)))
        .when(gpu.mig_enabled, |row| row.child(label("MIG Enabled", p)))
        .child(
            row()
                .flex_1()
                .min_w_0()
                .flex_wrap()
                .gap(dp(4.))
                .when_some(view.fallback, |r, label| {
                    r.text_color(rgb(p.muted)).child(label)
                })
                .children(
                    view.owners
                        .iter()
                        .map(|a| user(&a.user, host, view.users, p)),
                ),
        )
        .child(
            div()
                .font_family(MONO)
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(dp(17.))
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
        .child(div().h(dp(76.)).child(chart::chart(
            &view.observed.utilization_history,
            Some(&view.observed.memory_history),
            tint,
        )))
        .child(
            div()
                .grid()
                .grid_cols(3)
                .gap(dp(6.))
                .pt(dp(7.))
                .border_t_1()
                .border_color(rgb(p.line))
                .children(readings.into_iter().map(|(name, value)| {
                    div().line_height(dp(15.)).child(label(name, p)).child(
                        div()
                            .font_family(MONO)
                            .text_size(dp(11.5))
                            .child(value.unwrap_or_else(|| "—".into())),
                    )
                })),
        )
}
