use crate::{
    app::Fleetop,
    model::Snapshot,
    ui::{
        Colors, MONO, dp,
        metrics::{memory, percent},
        motion::{GpuDisplay, Occupancy},
        organize, palette, row, status, status_dot,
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

fn reading(view: GpuDisplay) -> String {
    let gpu = view.frame;
    let users = view.fallback.map(str::to_owned).unwrap_or_else(|| {
        view.owners
            .iter()
            .map(|a| a.user.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    });
    format!(
        "GPU {} · {users} · {} · {}",
        gpu.index,
        percent(gpu.utilization),
        memory(&gpu.memory)
    )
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
    let index = view.frame.index;
    let scale = app.layout.scale.factor();
    let fading = app.motion.fading(host, &view);
    let opacity = fading.as_ref().map_or(1., |(_, alpha)| 1. - alpha);
    row()
        .id(("gpu", index as usize))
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
            Tooltip::element(move |_, cx| {
                let text = entity.upgrade().and_then(|entity| {
                    let app = entity.read(cx);
                    let host = crate::ui::dashboard::find_host(app.sessions.sections(), &alias)?;
                    app.motion
                        .gpus(host)
                        .find(|gpu| gpu.frame.index == index)
                        .map(reading)
                });
                div().children(text)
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
    let free = host.free_gpus();
    let live = host.live();
    let empty = host.gpus.is_empty();
    let mut models = Vec::new();
    for gpu in &host.gpus {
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
            let tip = models.join(", ");
            name.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        });
    let header = row()
        .h(dp(HEADER_HEIGHT))
        .gap(dp(7.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(if live && free > 0 { p.text } else { p.muted }))
        .child(status_dot(host, p))
        .children(organize::alert_bell(app, &host.alias))
        .when(app.layout.note(&host.alias).is_some(), |header| {
            header.child(crate::ui::notes::glyph(app, &host.alias, cx))
        })
        .child(name)
        .when(!empty, |r| {
            r.child(
                div()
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
        .child(
            organize::actions(app, &host.alias, false, cx)
                .ml_auto()
                .when(
                    app.menu_host.as_ref() != Some(&host.alias) && !app.editing_note(&host.alias),
                    |a| a.invisible().group_hover("overview-card", |s| s.visible()),
                ),
        );
    let body = body();
    let body = if !empty {
        body.mx(dp(-4.))
            .grid()
            .grid_cols(GPU_COLUMNS)
            .opacity(if live { 1. } else { 0.4 })
            .children(app.motion.gpus(host).map(|view| slot(view, host, app, cx)))
    } else if host.failure.is_some() {
        body.text_size(dp(11.))
            .text_color(rgb(p.error))
            .child("Unreachable")
    } else {
        body.children(status(host, p))
    };
    frame(card.group("overview-card"))
        .rounded(dp(12.))
        .child(header)
        .child(body)
}
