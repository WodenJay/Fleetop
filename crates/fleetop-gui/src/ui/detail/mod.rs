mod cpu;
mod gpu_chart;
mod ignored;
mod process_table;
mod summary;

pub(super) use process_table::Table;

use super::{Colors, MONO, chart, dot, dp, metrics, palette, row, scale, status, status_dot};
use crate::{app::Fleetop, model::Snapshot, peek::Part};
use gpui_kit::{prelude::*, *};
use std::{cell::Cell, rc::Rc, time::Instant};

pub(super) type Origin = Rc<Cell<Bounds<Pixels>>>;
pub(crate) struct Detail {
    pub(super) alias: String,
    pub(super) origin: Origin,
    pub(super) focus: FocusHandle,
    started: Instant,
    pub(super) closing: bool,
    pub(super) table: Table,
}

impl Fleetop {
    pub(super) fn open_detail(
        &mut self,
        alias: String,
        origin: Origin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_detail(alias, origin, Table::default(), window, cx);
    }

    pub(super) fn show_detail(
        &mut self,
        alias: String,
        origin: Origin,
        table: Table,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.overlays.set_detail(Some(Detail {
            alias,
            origin,
            focus,
            started: Instant::now(),
            closing: false,
            table,
        }));
        cx.notify();
    }

    /// Esc only reaches the app through a focused element.
    pub(crate) fn focus_detail(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(detail) = self.overlays.detail() {
            window.focus(&detail.focus, cx);
        }
    }

    pub(super) fn close_detail(&mut self, cx: &mut Context<Self>) {
        if let Some(detail) = self.overlays.detail_mut()
            && !detail.closing
        {
            detail.closing = true;
            detail.started = Instant::now();
            cx.notify();
        }
    }

    pub(super) fn detail_layer(
        &mut self,
        width: f32,
        window: &mut Window,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let p = palette(cx);
        let tiled = self.peek.tiled();
        // In a peek, the detail of the main window only fades out.
        let fading = !tiled || self.overlays.detail().is_none();
        let pages = if fading { self.pages(window) } else { 1. };
        if pages == 0. || (fading && self.stats.open) {
            return None;
        }
        let monitoring = self.layout.shared.monitoring();
        if !monitoring.cpu() {
            self.overlays.page_mut()?.table.hide_cpu();
        }
        let detail = self.overlays.page()?;
        // A restored detail has no card until the first dashboard arrives.
        if !self.sessions.connected() && self.sessions.error.is_none() && !detail.closing {
            return None;
        }
        let elapsed = detail.started.elapsed().as_secs_f32();
        let closing = detail.closing;
        let current = self.sessions.sections().iter().find_map(|section| {
            section
                .hosts
                .iter()
                .find(|host| host.alias == detail.alias)
                .map(|host| (section, host))
        });
        let Some((section, host)) = current.filter(|_| !closing || elapsed < 0.34) else {
            if !(tiled && fading) {
                self.overlays.set_detail(None);
            }
            return None;
        };
        let content_width = (width - 56.).min(1444.);
        let back = super::back_link("all-servers", "All servers", p)
            .w(dp(128.))
            .mb(dp(10.))
            .on_click(cx.listener(|app, _, _, cx| app.close_detail(cx)));
        let name = self.layout.display_name(&host.alias);
        let cpu_view = self.layout.cpu_view();
        let title = row()
            .flex_wrap()
            .gap(dp(10.))
            .mb(dp(18.))
            .text_color(rgb(p.secondary))
            .child(status_dot(host, p))
            .child(
                div()
                    .text_size(dp(21.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(p.text))
                    .child(name.to_owned()),
            )
            .when(name != host.alias, |r| {
                r.child(div().font_family(MONO).child(host.alias.clone()))
            })
            .when_some(
                host.gpus
                    .first()
                    .filter(|_| !cpu_view && !host.vendor_labels() && !super::mixed_models(host)),
                |r, gpu| {
                    r.child(
                        div()
                            .rounded_full()
                            .bg(rgb(p.highlight))
                            .px(dp(9.))
                            .child(format!("{}  × {}", gpu.model, host.gpus.len())),
                    )
                },
            )
            .when(cpu_view, |r| r.children(host.cpu.model.clone()))
            .child(section.name.clone())
            .child(div().flex_1())
            .child(super::organize::actions(self, &host.alias, true, cx))
            .when(
                host.failure.as_ref().is_some_and(|f| f.can_retry_now()),
                |title| {
                    let alias = host.alias.clone();
                    title.child(
                        gpui_kit::component::button::Button::new("retry")
                            .label("Retry now")
                            .on_click(cx.listener(move |app, _, _, cx| app.retry(&alias, cx))),
                    )
                },
            );
        let shown = self.motion.display(host);
        let rules = self.layout.ignored(&host.alias);
        let body = div()
            .w(dp(content_width))
            .pt(dp(18.))
            .pb(dp(if tiled { 24. } else { 100. }))
            .child(back)
            .child(title)
            .children(if cpu_view {
                super::cpu::status(host, p)
            } else {
                status(host, p)
            })
            .when(host.last_seen.is_some(), |body| {
                body.child(
                    div()
                        .opacity(if host.live() { 1. } else { 0.5 })
                        .when(cpu_view, |v| {
                            v.child(cpu::detail(
                                host,
                                shown,
                                content_width,
                                (!monitoring.gpu()).then_some(&self.motion.users),
                                cx,
                            ))
                        })
                        .when(!cpu_view, |v| {
                            v.child(summary::summary(
                                host,
                                shown,
                                &self.motion.users,
                                content_width,
                                monitoring.cpu(),
                                p,
                            ))
                            .child(gpu_chart::devices(
                                host,
                                &self.motion,
                                content_width,
                                p,
                            ))
                        }),
                )
            })
            .when(
                !cpu_view && (host.last_seen.is_some() || !rules.is_empty()),
                |body| {
                    let table = detail.table.render(
                        host,
                        rules,
                        &self.motion.users,
                        content_width,
                        monitoring.cpu(),
                        cx,
                    );
                    body.child(
                        table.when(!host.live() && !detail.table.ignored, |t| t.opacity(0.5)),
                    )
                },
            );
        let mut layer = div()
            .absolute()
            .inset_0()
            .occlude()
            .opacity(pages)
            .track_focus(&detail.focus);
        if elapsed < 0.43 {
            window.request_animation_frame();
            let origin = detail.origin.clone();
            let t = (elapsed / 0.34).min(1.);
            let eased = 1. - (1. - t).powi(3);
            let progress = if closing { 1. - eased } else { eased };
            let alpha = if closing { 1. - t } else { 1. };
            layer = layer.child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let start = origin.get();
                        let rect = Bounds::new(
                            start.origin + (bounds.origin - start.origin) * progress,
                            start.size + (bounds.size - start.size).map(|n| n * progress),
                        );
                        window.paint_quad(
                            fill(rect, rgba(p.panel << 8 | (alpha * 255.) as u32))
                                .corner_radii(px(14. * scale(window) * (1. - progress))),
                        );
                    },
                )
                .absolute()
                .inset_0(),
            );
        }
        let opacity = if closing {
            1. - elapsed / 0.15
        } else {
            (elapsed - 0.15) / 0.28
        };
        Some(
            layer.child(
                div()
                    .id("host-detail")
                    .size_full()
                    .overflow_y_scroll()
                    .bg(rgb(p.bg))
                    .when(self.staged(window), |layer| {
                        layer.rounded_b(px(crate::peek::RADIUS))
                    })
                    .px(dp((width - content_width) / 2.))
                    .opacity(opacity.clamp(0., 1.))
                    .child(if tiled && !fading && !closing {
                        super::fit_peek(Part::Page, body, 0., cx)
                    } else {
                        body
                    }),
            ),
        )
    }
}

fn panel(p: Colors) -> Div {
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .gap(dp(7.))
        .p(dp(12.))
        .rounded(dp(12.))
        .bg(rgb(p.panel))
        .border_1()
        .border_color(rgb(p.line))
}
fn label(text: &'static str, p: Colors) -> Div {
    div()
        .text_size(dp(10.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(p.muted))
        .child(text)
}
fn heading(text: &'static str, p: Colors) -> Div {
    row()
        .flex_wrap()
        .mt(dp(24.))
        .mb(dp(10.))
        .gap(dp(12.))
        .text_size(dp(11.5))
        .text_color(rgb(p.muted))
        .child(
            div()
                .text_size(dp(13.))
                .text_color(rgb(p.text))
                .font_weight(FontWeight::SEMIBOLD)
                .child(text),
        )
}
pub(super) fn user(name: &str, host: &Snapshot, users: &metrics::UserColors, p: Colors) -> Div {
    let login = host.ssh_user.as_str();
    let tint = users.color(name, login, p);
    row()
        .gap(dp(4.))
        .min_w_0()
        .text_size(dp(11.))
        .rounded_full()
        .px(dp(5.))
        .bg(rgb(p.highlight))
        .text_color(rgb(tint))
        .when(name == login, |c| c.border_1().border_color(rgb(p.mine)))
        .child(dot(tint))
        .child(div().truncate().child(if name == login {
            format!("{name} · You")
        } else {
            name.into()
        }))
}
pub(super) fn duration(secs: u64) -> String {
    if secs >= 86400 {
        format!("{}d {}h", secs / 86400, secs / 3600 % 24)
    } else {
        format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
    }
}
