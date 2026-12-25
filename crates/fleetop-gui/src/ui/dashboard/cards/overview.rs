use crate::{
    app::Fleetop,
    model::{Occupancy, Snapshot},
    ui::{
        Colors, MONO, dp,
        metrics::{memory, percent},
        motion::GpuDisplay,
        organize, palette, row, stale_label, status, status_dot,
    },
};
use gpui_kit::{component::tooltip::Tooltip, prelude::*, *};

pub(super) const GPU_COLUMNS: u16 = 8;

pub(in crate::ui::dashboard) fn ring(p: Colors) -> Div {
    div()
        .size(dp(13.))
        .rounded_full()
        .border(dp(1.5))
        .border_color(rgb(p.muted).opacity(0.75))
}

fn marker(view: &GpuDisplay, p: Colors, scale: f32) -> Div {
    match view.occupancy {
        Occupancy::Free => ring(p),
        Occupancy::Unknown => div()
            .font_weight(FontWeight::SEMIBOLD)
            .font_family(MONO)
            .text_size(dp(12.))
            .text_color(rgb(p.muted))
            .child("?"),
        Occupancy::Taken => {
            let u = f32::from(view.frame.utilization.unwrap_or_default().min(100)) / 100.;
            let color = rgb(view.tint(p));
            div()
                .size(dp(13.))
                .rounded_full()
                .bg(rgb(p.raised).blend(color.opacity(0.5 + 0.5 * u)))
                .when(u > 0., |dot| {
                    dot.shadow(vec![BoxShadow {
                        color: color.opacity(0.6 * u).into(),
                        blur_radius: px(9. * scale * u),
                        inset: false,
                        offset: point(px(0.), px(0.)),
                        spread_radius: px(0.),
                    }])
                })
        }
    }
}

fn reading(view: &GpuDisplay) -> String {
    let gpu = view.frame;
    let users = view.fallback.map(str::to_owned).unwrap_or_else(|| {
        view.owners
            .iter()
            .map(|a| a.user.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    });
    let qualified = view.host.vendor_labels();
    let usage = percent(gpu.utilization);
    let memory = memory(&gpu.memory);
    if qualified || crate::ui::mixed_models(view.host) {
        let vendor = gpu.id.vendor;
        format!(
            "{} · {} · {users} · {} {usage} · {memory}",
            vendor.device_label(&gpu.index),
            gpu.model,
            crate::ui::activity(vendor)
        )
    } else {
        format!("GPU {} · {users} · {usage} · {memory}", gpu.index)
    }
}

/// Time since each owner's oldest process on this GPU started. Owners are only
/// named when they share it, as the reading above already names a sole owner.
fn runtime(view: &GpuDisplay) -> Option<String> {
    let id = &view.observed.id;
    let times: Vec<_> = view
        .owners
        .iter()
        .filter_map(|owner| {
            let secs = view.host.oldest_runtime_secs(id, &owner.user)?;
            Some(if view.owners.len() > 1 {
                format!("{} {}", owner.user, duration(secs))
            } else {
                duration(secs)
            })
        })
        .collect();
    (!times.is_empty()).then(|| times.join(" · "))
}

fn duration(secs: u64) -> String {
    let (days, hours, mins) = (secs / 86400, secs / 3600 % 24, secs / 60 % 60);
    if days > 0 {
        format!("{days}d {hours}h {mins}m")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else if mins > 0 {
        format!("{mins}m")
    } else {
        "<1m".into()
    }
}

fn slot(
    view: GpuDisplay,
    host: &Snapshot,
    app: &Fleetop,
    cx: &Context<Fleetop>,
) -> impl IntoElement {
    let p = palette(cx);
    let entity = cx.weak_entity();
    let alias = host.alias.clone();
    let id = view.frame.id.clone();
    let scale = app.layout.scale.factor();
    let fading = app.motion.fading(host, &view);
    let opacity = fading.as_ref().map_or(1., |(_, alpha)| 1. - alpha);
    row()
        .id(SharedString::from(format!(
            "gpu:{:?}:{}",
            id.vendor, id.physical
        )))
        .relative()
        .justify_center()
        .h(dp(21.))
        .child(marker(&view, p, scale).opacity(opacity))
        .when_some(fading, |slot, (old, alpha)| {
            slot.child(marker(&old, p, scale).absolute().opacity(alpha))
        })
        .tooltip(move |window, cx| {
            let entity = entity.clone();
            let alias = alias.clone();
            let id = id.clone();
            Tooltip::element(move |_, cx| {
                let muted = rgb(palette(cx).muted);
                let lines = entity.upgrade().and_then(|entity| {
                    let app = entity.read(cx);
                    let host = crate::ui::dashboard::find_host(app.sessions.sections(), &alias)?;
                    app.motion
                        .gpus(host)
                        .find(|gpu| gpu.frame.id == id)
                        .map(|gpu| (reading(&gpu), runtime(&gpu)))
                });
                div().when_some(lines, |tip, (reading, runtime)| {
                    tip.child(reading)
                        .children(runtime.map(|time| div().text_color(muted).child(time)))
                })
            })
            .build(window, cx)
        })
}

const HEADER_HEIGHT: f32 = 20.;

fn frame<T: Styled>(card: T) -> T {
    card.min_w_0().pt(dp(10.)).px(dp(12.)).pb(dp(12.))
}

fn body() -> Div {
    div().mt(dp(7.)).min_h(dp(21.))
}

pub(super) fn measure_message(host: &Snapshot, p: Colors) -> Div {
    frame(div().invisible().border_1())
        .child(div().h(dp(HEADER_HEIGHT)))
        .child(body().children(status(host, p)))
}

pub(super) fn card(
    card: Stateful<Div>,
    host: &Snapshot,
    app: &Fleetop,
    cx: &Context<Fleetop>,
) -> Stateful<Div> {
    let p = palette(cx);
    let qualified = host.vendor_labels();
    let free = super::rows(host, app).filter(|g| g.observed.idle()).count();
    let live = host.live();
    let empty = host.gpus.is_empty();
    let mut models = Vec::new();
    for gpu in super::rows(host, app).map(|g| g.observed) {
        if !models.contains(&gpu.model.as_str()) {
            models.push(gpu.model.as_str());
        }
    }
    let name = div()
        .id("name")
        .min_w_0()
        .truncate()
        .child(app.layout.display_name(&host.alias).to_owned())
        .when(!empty, |name| {
            let mut tip = models.join(", ");
            if qualified && let Some(stale) = stale_label(host) {
                tip.push_str(&format!("\n{stale}"));
            }
            name.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        });
    let header = row()
        .h(dp(HEADER_HEIGHT))
        .gap(dp(7.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(if live && free > 0 { p.text } else { p.muted }))
        .child(status_dot(host, p))
        .children(organize::alert_bell(app, &host.alias))
        .child(name)
        .when(app.filters.criteria.active(), |r| {
            r.child(
                div()
                    .flex_shrink_0()
                    .text_size(dp(10.5))
                    .text_color(rgb(p.secondary))
                    .child(format!(
                        "{}/{}",
                        super::rows(host, app).count(),
                        host.gpus.len()
                    )),
            )
        })
        .when(!empty && !qualified, |r| {
            r.child(
                div()
                    .id("free-count")
                    .when_some(stale_label(host), |badge, tip| {
                        badge.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    })
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(rgb(p.raised))
                    .px(dp(6.))
                    .font_family(MONO)
                    .font_weight(FontWeight::NORMAL)
                    .text_size(dp(10.5))
                    .child(if live {
                        free.to_string()
                    } else {
                        "stale".into()
                    }),
            )
        })
        .child(organize::actions(app, &host.alias, false, cx).ml_auto());
    // A late sample already has a stale label. Keep its timestamp out of the row layout.
    let body = body().when(
        empty || host.failure.is_some() || !host.vendor_errors.is_empty(),
        |body| body.children(status(host, p)),
    );
    let body = if empty {
        body
    } else if qualified {
        body.child(
            super::groups(
                host,
                app,
                |gpu| slot(gpu, host, app, cx).into_any_element(),
                true,
            )
            .opacity(if live { 1. } else { 0.4 }),
        )
    } else {
        body.child(
            div()
                .mx(dp(-4.))
                .grid()
                .grid_cols(GPU_COLUMNS)
                .opacity(if live { 1. } else { 0.4 })
                .children(super::rows(host, app).map(|view| slot(view, host, app, cx))),
        )
    };
    frame(card).rounded(dp(12.)).child(header).child(body)
}

#[cfg(test)]
mod tests {
    use super::{duration, runtime};
    use crate::ui::motion::Motion;

    #[test]
    fn mixed_model_tooltip_identifies_the_shared_device_and_both_users() {
        let host = crate::monitor::sample_frame(
            b"@fleetop:gpu
0,A100,0,0,81920
1,H100,10,300,81920
@fleetop:gpu-status 0
@fleetop:process
gpu 0
job 1 1 100
job 1 2 200
ps 1 sam 1 1
ps 2 lee 1 1
@fleetop:end
",
        );
        let motion = Motion::default();
        let line = super::reading(&motion.gpus(&host).nth(1).unwrap());
        assert!(
            line.contains("H100") && line.contains("sam") && line.contains("lee"),
            "{line}"
        );
    }

    #[test]
    fn tooltip_distinguishes_idle_from_missing_telemetry() {
        let host = crate::monitor::sample_frame(
            b"@fleetop:gpu
@fleetop:source tpu
0,v4,-,-,-
1,v4,0,-,32768
@fleetop:gpu-status 0
@fleetop:process
gpu 0
@fleetop:end
",
        );
        let motion = Motion::default();
        let lines: Vec<_> = motion.gpus(&host).map(|gpu| super::reading(&gpu)).collect();
        assert_eq!(
            lines,
            [
                "TPU 0 · v4 · Idle · Duty cycle — · —/— GiB",
                "TPU 1 · v4 · Unknown · Duty cycle 0% · —/32 GiB"
            ]
        );
    }

    #[test]
    fn runtime_follows_the_oldest_process_of_each_owner_on_the_gpu() {
        let host = crate::monitor::sample_frame(
            b"@fleetop:gpu
0, T4, 50, 500, 16384, Disabled
1, T4, 50, 500, 16384, Disabled
2, T4, 0, 0, 16384, Disabled
@fleetop:gpu-status 0
@fleetop:process
job 0 1 100
job 0 2 100
gpu 0
job 1 2 100
job 1 3 100
gpu 1
gpu 2
ps 1 lee 1 93600
ps 2 lee 1 600
ps 3 sam 1 7200
@fleetop:end
",
        );
        let motion = Motion::default();
        let lines: Vec<_> = motion.gpus(&host).map(|gpu| runtime(&gpu)).collect();
        assert_eq!(
            lines,
            [
                Some("1d 2h 0m".into()),
                Some("lee 10m · sam 2h 0m".into()),
                None
            ]
        );
        assert_eq!(duration(59), "<1m");
    }
}
