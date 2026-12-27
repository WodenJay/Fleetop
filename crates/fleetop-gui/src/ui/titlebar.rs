use std::{
    sync::{Arc, LazyLock},
    time::Duration,
};

use fleetop_core::daemon::Monitoring;
use gpui_kit::{
    assets::IconName,
    component::{
        Icon, Sizable, TitleBar,
        button::{Button, ButtonVariants},
        input::Input,
        menu::{DropdownMenu, PopupMenuItem},
        tooltip::Tooltip,
    },
    prelude::*,
    *,
};

use super::{Colors, MONO, dot, dp, palette, row};
use crate::{
    app::{Counts, Fleetop, Totals},
    settings::Mode,
};

const BAR: f32 = 50.;

fn search_expanded(focused: bool, text: &str) -> bool {
    focused || !text.is_empty()
}

pub(super) static LOGO: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        fleetop_core::ICON_72_PNG.to_vec(),
    ))
});

pub(super) fn vendor_summary(totals: &Totals, narrow: bool) -> Div {
    let columns = if narrow {
        totals.vendors.len().min(2)
    } else {
        totals.vendors.len()
    };
    div()
        .grid()
        .grid_cols(columns as u16)
        .gap_x(dp(8.))
        .text_size(dp(10.5))
        .line_height(dp(12.))
        .children(totals.vendors.iter().map(|(vendor, counts)| {
            div()
                .whitespace_nowrap()
                .child(super::summary(*counts, *vendor))
        }))
}

impl Fleetop {
    pub(super) fn set_cpu_view(&mut self, cpu: bool, cx: &mut Context<Self>) {
        if self.layout.shared.monitoring() == Monitoring::Both && self.layout.cpu_view != cpu {
            self.layout.cpu_view = cpu;
            self.layout.save();
            cx.notify();
        }
    }

    fn resource_switch(&self, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        row()
            .border_1()
            .border_color(rgb(p.line))
            .rounded(dp(8.))
            .p(dp(2.))
            .gap(dp(2.))
            .children([(false, "GPU"), (true, "CPU")].map(|(cpu, label)| {
                let selected = self.layout.cpu_view == cpu;
                row()
                    .id(label)
                    .cursor_pointer()
                    .h(dp(22.))
                    .px(dp(7.))
                    .rounded(dp(6.))
                    .text_size(dp(12.))
                    .text_color(rgb(if selected { p.text } else { p.muted }))
                    .when(selected, |item| item.bg(rgb(p.highlight)))
                    .hover(move |item| item.text_color(rgb(p.text)))
                    .child(label)
                    .tooltip(move |window, cx| {
                        Tooltip::new("Switch GPU / CPU (R)").build(window, cx)
                    })
                    .on_click(cx.listener(move |app, _, _, cx| app.set_cpu_view(cpu, cx)))
            }))
    }

    fn mode_switch(&self, labels: bool, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let segment = |mode, label: &'static str| {
            let selected = self.layout.mode == mode;
            let ink = rgb(if selected { p.text } else { p.muted });
            let icon = match mode {
                Mode::Cards => div()
                    .flex()
                    .flex_col()
                    .gap(dp(2.))
                    .children((0..2).map(|_| {
                        div()
                            .w(dp(12.))
                            .h(dp(5.))
                            .rounded(dp(1.5))
                            .border_1()
                            .border_color(ink)
                    })),
                Mode::Overview => div()
                    .grid()
                    .grid_cols(3)
                    .gap(dp(1.5))
                    .size(dp(12.))
                    .children((0..9).map(|_| div().size(dp(3.)).rounded_full().bg(ink))),
            };
            row()
                .id(label)
                .cursor_pointer()
                .h(dp(22.))
                .px(dp(if labels { 8. } else { 6. }))
                .gap(dp(5.))
                .rounded(dp(6.))
                .text_size(dp(12.))
                .text_color(ink)
                .when(selected, |s| s.bg(rgb(p.highlight)))
                .hover(move |s| s.text_color(rgb(p.text)))
                .child(icon)
                .when(labels, |s| s.child(label))
                .tooltip(move |window, cx| {
                    Tooltip::new(format!(
                        "{label} ({} O)",
                        if cfg!(target_os = "macos") {
                            "Cmd"
                        } else {
                            "Ctrl"
                        }
                    ))
                    .build(window, cx)
                })
                .on_click(cx.listener(move |app, _, window, cx| app.set_mode(mode, window, cx)))
        };
        row()
            .border_1()
            .border_color(rgb(p.line))
            .rounded(dp(8.))
            .p(dp(2.))
            .gap(dp(2.))
            .child(segment(Mode::Cards, "Cards"))
            .child(segment(Mode::Overview, "Overview"))
    }

    /// The filled part of the title bar, as tall as it shows, and its opacity. A tile
    /// has no title bar.
    pub(crate) fn titlebar_fill(&self, width: f32) -> Option<(Rems, f32)> {
        let open = 1. - self.tile_progress();
        (open > 0.).then(|| (dp(BAR.min(self.bar_height(width) * open)), open))
    }

    pub(super) fn bar_height(&self, width: f32) -> f32 {
        if width
            > if self.settings.is_some() {
                1220.
            } else {
                1440.
            }
        {
            BAR
        } else {
            80.
        }
    }

    pub(super) fn tile_summary(
        &self,
        tile: f32,
        width: f32,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        // Reserve both sides before hover so Exit tile never shifts the summary.
        let tiny = width < 220.;
        let inset = if tiny { 20. } else { 40. };
        let available = width - 2. * inset;
        row()
            .id("tile-summary")
            .flex_shrink_0()
            .h(dp(26. * tile))
            .relative()
            .overflow_hidden()
            .opacity(tile)
            .whitespace_nowrap()
            .child(
                row()
                    .flex_1()
                    .min_w_0()
                    .mx(dp(inset))
                    .justify_center()
                    .overflow_hidden()
                    .child(self.summary(available, true, cx).flex_shrink_0()),
            )
            .on_hover(cx.listener(|app, hovered, _, cx| {
                app.motion.restore_hover = *hovered;
                cx.notify();
            }))
            .when(self.motion.restore_hover, |bar| {
                bar.child(
                    row()
                        .absolute()
                        .right(dp(if tiny { 0. } else { 12. }))
                        .h_full()
                        .child(
                            Button::new("restore-tile")
                                .ghost()
                                .map(|b| if tiny { b.xsmall() } else { b.small() })
                                .icon(Icon::new(IconName::Maximize))
                                .tooltip("Exit tile")
                                .on_click(
                                    cx.listener(|app, _, window, cx| app.toggle_tile(window, cx)),
                                )
                                .with_animation(
                                    "restore-fade",
                                    Animation::new(Duration::from_millis(120)),
                                    |button, t| button.opacity(t),
                                ),
                        ),
                )
            })
    }

    pub(super) fn animate_search(&mut self, window: &mut Window, cx: &Context<Self>) {
        // The stage never has the focus, so it would fight with an open main window.
        if self.staged(window) && self.main.open(cx) {
            return;
        }
        let focused = self.search.focus_handle(cx).is_focused(window);
        let expanded = search_expanded(focused, &self.search.read(cx).value());
        let target = if expanded { 1. } else { 0. };
        let now = std::time::Instant::now();
        let step = self
            .motion
            .search_frame
            .take()
            .map_or(0., |last| (now - last).as_secs_f32() / 0.15);
        let current = &mut self.motion.search;
        *current += (target - *current).clamp(-step, step);
        if *current != target {
            self.motion.search_frame = Some(now);
            window.request_animation_frame();
        }
    }

    pub(super) fn titlebar(
        &self,
        width: f32,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let p = palette(cx);
        let live = self.sessions.hosts().any(|host| host.live());
        let inline = self.bar_height(width) == BAR;
        let labels = width >= 850.;
        let hidden: Vec<_> = self
            .aliases
            .iter()
            .filter(|alias| self.layout.hidden.contains(*alias))
            .map(|alias| {
                let name = self.layout.display_name(alias);
                let label = if name == alias {
                    alias.clone()
                } else {
                    format!("{name} · {alias}")
                };
                (alias.clone(), label)
            })
            .collect();
        let view = cx.entity().downgrade();
        let brand = row()
            .gap(dp(9.))
            .text_size(dp(13.5))
            .font_weight(FontWeight::SEMIBOLD)
            .child(img(Arc::clone(&LOGO)).size(dp(24.)))
            .when(width > 570., |bar| bar.child("Fleetop"))
            .when(width > 690., |bar| {
                bar.child(
                    row()
                        .gap(dp(6.))
                        .rounded_full()
                        .bg(rgb(p.raised))
                        .px(dp(8.))
                        .h(dp(19.))
                        .text_color(rgb(p.secondary))
                        .text_size(dp(10.))
                        .when(live, |badge| {
                            badge.child(dot(p.online).with_animation(
                                "pulse",
                                Animation::new(Duration::from_secs(1)).repeat(),
                                |dot, t| dot.opacity(1. - 0.55 * t),
                            ))
                        })
                        .when(!live, |badge| badge.child(dot(p.muted)))
                        .child(if live { "LIVE" } else { "OFFLINE" }),
                )
            });
        let settings = self.settings.is_some();
        let gear = div()
            .relative()
            .child(
                Button::new("settings")
                    .ghost()
                    .small()
                    .icon(Icon::new(IconName::Settings))
                    .tooltip(if cfg!(target_os = "macos") {
                        "Settings (Cmd ,)"
                    } else {
                        "Settings (Ctrl ,)"
                    })
                    .when(settings, |button| button.bg(rgb(p.line)))
                    .on_click(cx.listener(|app, _, window, cx| app.toggle_settings(window, cx))),
            )
            .when(self.updates.read(cx).available(), |button| {
                button.child(dot(p.online).absolute().top_0().right_0())
            });
        let controls = row()
            // Windows treats unoccluded title bar content as a drag area and swallows clicks.
            .occlude()
            .gap(dp(4.))
            .when(!settings && !self.stats.open, |bar| {
                let switch = self.layout.shared.monitoring() == Monitoring::Both;
                let reserved = if labels { 782. } else { 679. } - if switch { 0. } else { 94. };
                let full = (width - reserved).clamp(70., 260.);
                let t = self.motion.search;
                let search = div()
                    .w(dp(26. + (full - 26.) * t))
                    .min_w_0()
                    .overflow_hidden();
                bar.when(switch, |bar| {
                    bar.child(self.resource_switch(cx).flex_shrink_0())
                })
                .child(self.mode_switch(labels, cx).flex_shrink_0())
                .child(if t == 0. && self.motion.search_frame.is_none() {
                    search.child(
                        Button::new("search")
                            .ghost()
                            .small()
                            .icon(Icon::new(IconName::Search))
                            .tooltip("Filter hosts (Ctrl K)")
                            .on_click(
                                cx.listener(|app, _, window, cx| app.focus_search(window, cx)),
                            ),
                    )
                } else {
                    search.child(
                        Input::new(&self.search)
                            .small()
                            .cleanable(true)
                            .prefix(Icon::new(IconName::Search).small())
                            .when(
                                full >= 200. && self.search.read(cx).value().is_empty(),
                                |input| {
                                    input.suffix(
                                        div()
                                            .text_size(dp(10.))
                                            .text_color(rgb(p.muted))
                                            .child("Ctrl K"),
                                    )
                                },
                            ),
                    )
                })
            })
            .when(!settings && !self.stats.open && !hidden.is_empty(), |bar| {
                bar.child(
                    Button::new("hidden")
                        .ghost()
                        .small()
                        .icon(Icon::new(IconName::EyeOff))
                        .label(if width > 600. {
                            format!("{} hidden", hidden.len())
                        } else {
                            hidden.len().to_string()
                        })
                        .dropdown_menu(move |mut menu, _, _| {
                            menu = menu.scrollable(true).label("Restore hidden hosts");
                            for (alias, label) in &hidden {
                                let view = view.clone();
                                let alias = alias.clone();
                                menu = menu.item(PopupMenuItem::new(label.clone()).on_click(
                                    move |_, _, cx| {
                                        let _ = view.update(cx, |app, cx| app.restore(&alias, cx));
                                    },
                                ));
                            }
                            let view = view.clone();
                            menu.separator()
                                .item(PopupMenuItem::new("Unhide all").on_click(move |_, _, cx| {
                                    let _ = view.update(cx, |app, cx| {
                                        let aliases = app.aliases.clone();
                                        app.edit_layout(
                                            |layout| layout.hidden.retain(|a| !aliases.contains(a)),
                                            cx,
                                        );
                                    });
                                }))
                        })
                        .anchor(Anchor::TopRight),
                )
            })
            .when(
                !settings && !self.stats.open && self.overlays.detail().is_none(),
                |bar| {
                    bar.child(
                        Button::new("tile")
                            .ghost()
                            .small()
                            .icon(Icon::new(IconName::Pin))
                            .tooltip("Pin as tile")
                            .on_click(
                                cx.listener(|app, _, window, cx| app.toggle_tile(window, cx)),
                            ),
                    )
                },
            )
            .child(gear);
        let summary = || self.summary(width, false, cx);
        let content = row()
            .flex_1()
            .px(dp(10.))
            .gap(dp(if width > 550. { 16. } else { 4. }))
            .whitespace_nowrap()
            .child(brand)
            .when(!settings, |bar| {
                bar.child(
                    div().occlude().child(
                        Button::new("statistics")
                            .ghost()
                            .small()
                            .icon(Icon::new(IconName::ChartColumn))
                            .tooltip("Statistics")
                            .when(self.stats.open, |b| b.bg(rgb(p.mine).opacity(0.16)))
                            .on_click(cx.listener(|app, _, window, cx| {
                                window.blur(cx);
                                app.toggle_stats(cx)
                            })),
                    ),
                )
            })
            .when(inline, |bar| bar.child(summary()))
            .child(div().flex_1())
            .child(controls);
        let bar = if self.staged(window) {
            // A peek cannot be moved, maximized or closed, and the stage fills the bar
            // to round it with its own corners.
            row()
                .h(dp(BAR))
                .border_b_1()
                .border_color(rgb(p.line))
                .child(content)
                .into_any_element()
        } else {
            TitleBar::new()
                // Linux's custom close button bypasses the native close request.
                .on_close_window(cx.listener(|app, _, window, cx| app.hide(window, cx)))
                .h(dp(BAR))
                .bg(rgb(p.title))
                .border_b_1()
                .border_color(rgb(p.line))
                .child(content)
                .into_any_element()
        };
        div().flex_shrink_0().child(bar).when(!inline, |view| {
            view.child(summary().justify_center().h(dp(30.)))
        })
    }

    fn summary(&self, width: f32, tile: bool, cx: &Context<Self>) -> Div {
        let totals = self.filter(cx).totals(self.sessions.hosts(), &self.layout);
        let p = palette(cx);
        let (online, unreachable) = (totals.online, totals.unreachable);
        if self.layout.cpu_view()
            && (self.settings.is_none() || !self.layout.shared.monitoring().gpu())
        {
            let usage = super::cpu::summary(self.sessions.hosts());
            return row()
                .text_size(dp(12.))
                .text_color(rgb(p.secondary))
                .child(if tile {
                    usage
                } else {
                    format!("{online} online  ·  {usage}  ·  {unreachable} unreachable")
                });
        }
        if !tile && !totals.nvidia_only() {
            return row()
                .gap(dp(10.))
                .text_color(rgb(p.secondary))
                .text_size(dp(11.))
                .when(width >= 500., |r| {
                    r.child(if width < 850. {
                        format!("{online} online\n{unreachable} unreachable")
                    } else {
                        format!("{online} online · {unreachable} unreachable")
                    })
                })
                .child(vendor_summary(&totals, width < 850.));
        }
        let Counts {
            devices,
            free,
            mine,
        } = totals.combined();
        let compact = width <= 600.;
        let tight = width < 420.;
        if tile && tight {
            return summary_line(
                [
                    (format!("{free}/{devices}"), "free", None),
                    (mine.to_string(), "yours", Some(p.mine)),
                ],
                width < 200.,
                p,
            );
        }
        let gpu_only = totals
            .vendors
            .keys()
            .all(|v| matches!(v, crate::model::Vendor::Nvidia | crate::model::Vendor::Amd));
        let device_label = match (gpu_only, devices) {
            (true, 1) => "GPU",
            (true, _) => "GPUs",
            (false, 1) => "device",
            (false, _) => "devices",
        };
        summary_line(
            [
                (
                    online.to_string(),
                    if compact {
                        "online"
                    } else if online == 1 {
                        "host online"
                    } else {
                        "hosts online"
                    },
                    None,
                ),
                (devices.to_string(), device_label, None),
                (free.to_string(), "free", None),
                (
                    mine.to_string(),
                    if compact { "yours" } else { "in use by you" },
                    Some(p.mine),
                ),
                (unreachable.to_string(), "unreachable", None),
            ],
            tight,
            p,
        )
    }
}

fn summary_line<const N: usize>(
    items: [(String, &'static str, Option<u32>); N],
    tight: bool,
    p: Colors,
) -> Div {
    row()
        .text_size(dp(if tight { 11. } else { 12.5 }))
        .text_color(rgb(p.secondary))
        .gap(dp(if tight { 3. } else { 8. }))
        .children(
            items
                .into_iter()
                .enumerate()
                .map(|(i, (count, label, accent))| {
                    row()
                        .gap(dp(4.))
                        .when(i > 0, |r| {
                            r.child(div().text_color(rgb(p.muted)).mr(dp(4.)).child("·"))
                        })
                        .when_some(accent, |r, color| r.child(dot(color)))
                        .child(
                            div()
                                .font_family(MONO)
                                .text_color(rgb(accent.unwrap_or(p.text)))
                                .child(count),
                        )
                        .child(label)
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::search_expanded;
    #[test]
    fn search_stays_visible_until_empty_and_unfocused() {
        assert!(search_expanded(true, ""));
        assert!(search_expanded(false, "lab-01"));
        assert!(!search_expanded(false, ""));
    }
}
