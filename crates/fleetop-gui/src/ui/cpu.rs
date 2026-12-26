use super::{
    Colors, MONO, chart, dp,
    metrics::{memory, percent, ram_bar},
    organize, palette, row, status_dot,
};
use crate::{app::Fleetop, model::Snapshot, settings::Mode};
use gpui_kit::{component::tooltip::Tooltip, prelude::*, *};

const HEAT: [u32; 10] = [
    0x292c36, 0x353c5d, 0x43578c, 0x527ccc, 0x55a9d5, 0x57cdbd, 0xa2db91, 0xefc470, 0xfa9763,
    0xf16d62,
];

pub(super) fn legend(compact: bool, p: Colors) -> Div {
    row()
        .gap(dp(5.))
        .text_size(dp(11.))
        .text_color(rgb(p.muted))
        .child(if compact { "Peak load" } else { "CPU load" })
        .child("0%")
        .child(
            row()
                .gap(dp(1.))
                .children(HEAT.map(|c| div().size(dp(9.)).rounded(dp(2.)).bg(rgb(c)))),
        )
        .child("100%")
}

pub(super) fn summary<'a>(hosts: impl Iterator<Item = &'a Snapshot>) -> String {
    let cpus = hosts.filter(|h| h.live()).map(|h| &h.cpu);
    crate::model::Cpu::usage(cpus).map_or_else(
        || "CPU —".into(),
        |(busy, total)| format!("{busy:.1} / {total} cores in use"),
    )
}

pub(super) fn usage(host: &Snapshot) -> String {
    host.cpu
        .used_cores
        .zip(host.cores)
        .map_or_else(|| "—".into(), |(v, n)| format!("{v:.1} / {n} cores"))
}

pub(super) fn status(h: &Snapshot, p: Colors) -> Option<Div> {
    if h.failure.is_some() || h.last_seen.is_none() {
        return super::status(h, p);
    }
    super::stale_label(h).map(|s| div().text_size(dp(11.)).text_color(rgb(p.muted)).child(s))
}

pub(super) enum Heatmap {
    Cards,
    Overview,
    Detail,
}

pub(super) fn map(h: &Snapshot, layout: Heatmap, p: Colors) -> Div {
    let compact = matches!(layout, Heatmap::Overview);
    let logical = &h.cpu.logical;
    if logical.is_empty() {
        return div()
            .text_color(rgb(p.muted))
            .text_size(dp(11.))
            .child("Per-CPU readings unavailable");
    }
    let cells = h.cpu.peaks(if compact { 32 } else { logical.len() });
    let cols = if cells.len() > 128 { 32 } else { 16 };
    let height = match layout {
        Heatmap::Cards => 12.,
        Heatmap::Overview => 8.,
        Heatmap::Detail => 24.,
    };
    let gap = if compact { 2. } else { 3. };
    div()
        .grid()
        .grid_cols(cols.min(cells.len()) as u16)
        .gap(dp(gap))
        .children(cells.enumerate().map(|(i, cell)| {
            let end = cell.last;
            let id = cell.first;
            let value = percent(cell.percent);
            let tip = if end == id {
                format!("CPU {id} · {value}")
            } else {
                format!("CPU {id}–{end} · peak {value}")
            };
            div()
                .id(("cpu", i))
                .min_w_0()
                .h(dp(height))
                .rounded(dp(2.5))
                .when_some(cell.percent, |d, v| {
                    d.bg(rgb(HEAT[(v as usize / 10).min(9)]))
                })
                .when(cell.percent.is_none(), |d| {
                    d.border_1().border_color(rgb(p.hover))
                })
                .hover(move |s| s.border_1().border_color(rgb(p.text)))
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        }))
}

pub(super) fn card(
    card: Stateful<Div>,
    h: &Snapshot,
    app: &Fleetop,
    cx: &Context<Fleetop>,
) -> Stateful<Div> {
    let p = palette(cx);
    let shown = app.motion.display(h);
    let compact = app.layout.mode == Mode::Overview;
    let name = app.layout.display_name(&h.alias);
    let header = row()
        .gap(dp(6.))
        .child(status_dot(h, p))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(dp(13.5))
                .font_weight(FontWeight::SEMIBOLD)
                .child(name.to_owned()),
        )
        .when(compact, |r| {
            r.child(div().font_family(MONO).child(percent(shown.cpu_percent)))
        })
        .child(organize::actions(app, &h.alias, false, cx));
    let ram = &shown.ram;
    let body = div()
        .flex()
        .flex_col()
        .flex_1()
        .gap(dp(9.))
        .text_size(dp(11.))
        .text_color(rgb(p.muted))
        .opacity(if h.live() { 1. } else { 0.5 });
    let card = card
        .flex()
        .flex_col()
        .flex_grow(1.)
        .min_w_0()
        .gap(dp(if compact { 6. } else { 9. }))
        .rounded(dp(12.))
        .p(dp(if compact { 9. } else { 12. }))
        .child(header)
        .children(status(h, p));
    if h.last_seen.is_none() {
        return card;
    }
    if compact {
        return card.child(
            body.child(map(shown, Heatmap::Overview, p)).child(
                row()
                    .gap(dp(6.))
                    .child("RAM")
                    .child(ram_bar(ram, 4., p).flex_1())
                    .child(memory(ram)),
            ),
        );
    }
    let mut subtitle = Vec::new();
    if name != h.alias {
        subtitle.push(h.alias.clone());
    }
    subtitle.extend(h.cpu.model.clone());
    if let Some(n) = h.cores {
        subtitle.push(format!("{n} threads"));
    }
    let metric = |label: &'static str, value: String, bar: Div, detail: String| {
        div()
            .min_w_0()
            .flex_1()
            .child(label)
            .child(
                row()
                    .gap(dp(8.))
                    .child(
                        div()
                            .text_size(dp(20.))
                            .text_color(rgb(p.text))
                            .font_family(MONO)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(value),
                    )
                    .child(bar),
            )
            .child(div().truncate().child(detail))
    };
    let cpu = metric(
        "CPU",
        percent(shown.cpu_percent),
        div()
            .flex_1()
            .h(dp(22.))
            .child(chart::chart(&h.cpu_history, None, p.mine)),
        usage(h),
    );
    let ram_pct = ram
        .used_mib
        .zip(ram.total_mib)
        .filter(|(_, n)| *n > 0)
        .map(|(v, n)| (100. * v as f64 / n as f64).round() as u8);
    let mem = metric(
        "RAM",
        percent(ram_pct),
        ram_bar(ram, 5., p).flex_1(),
        memory(ram),
    );
    let owners = row()
        .mt_auto()
        .pt(dp(7.))
        .border_t_1()
        .border_color(rgb(p.line))
        .gap(dp(5.))
        .children(h.cpu.top.iter().enumerate().map(|(i, (login, cores))| {
            let mine = login == &h.ssh_user;
            row()
                .min_w_0()
                .gap(dp(5.))
                .when(i > 0, |r| r.child("·"))
                .child(
                    div()
                        .truncate()
                        .text_color(rgb(p.secondary))
                        .when(mine, |d| d.font_weight(FontWeight::BOLD))
                        .child(if mine {
                            "You".to_owned()
                        } else {
                            login.clone()
                        }),
                )
                .child(div().font_family(MONO).child(format!("{cores:.1}")))
        }))
        .when(!h.cpu.top.is_empty(), |r| {
            r.child(div().flex_1()).child("cores")
        })
        .when(h.cpu.top.is_empty(), |r| r.child("Top users · —"));
    card.child(
        body.child(
            row()
                .gap(dp(6.))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .child(subtitle.join(" · ")),
                )
                .when(
                    app.layout.shared.monitoring().gpu() && !h.gpus.is_empty() && h.live(),
                    |r| {
                        r.child(div().text_color(rgb(p.secondary)).child(format!(
                            "{} {}/{} free",
                            if h.vendor_labels() { "Devices" } else { "GPU" },
                            h.free_gpus(),
                            h.gpus.len()
                        )))
                    },
                ),
        )
        .child(row().gap(dp(16.)).child(cpu).child(mem))
        .child(map(shown, Heatmap::Cards, p))
        .child(owners),
    )
}
