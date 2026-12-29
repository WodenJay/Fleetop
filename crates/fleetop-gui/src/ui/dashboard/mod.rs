mod glide;
mod reorder;
pub(super) use reorder::Reorder;
mod cards;

use gpui_kit::{
    assets::IconName,
    component::{Icon, Sizable, button::Button, button::ButtonVariants},
    prelude::*,
    *,
};

use super::{
    dp,
    filter::Filter,
    metrics::{segment, track},
    palette, row,
};
use crate::{
    app::Fleetop,
    model::Snapshot,
    peek::Part,
    settings::{PINNED, Section, UNREACHABLE},
};
use std::{cell::Cell, rc::Rc, time::Instant};

pub(super) struct Fold {
    group: String,
    height: Rc<Cell<Pixels>>,
    started: Instant,
    from: f32,
}

impl Fold {
    fn fraction(&self, collapsed: bool) -> f32 {
        let t = (self.started.elapsed().as_secs_f32() / 0.28).min(1.);
        let target = if collapsed { 0. } else { 1. };
        target + (self.from - target) * (1. - t).powi(3)
    }

    pub(super) fn held(&self, reorder: &Reorder) -> bool {
        reorder.expanded(&self.group)
    }

    pub(super) fn active(&self) -> bool {
        self.started.elapsed().as_secs_f32() < 0.28
    }

    fn open(group: String, now: Instant) -> Self {
        Self {
            group,
            height: Default::default(),
            started: now,
            from: 0.,
        }
    }

    fn close(fold: &mut Option<Self>, group: String) {
        let previous = fold.take().filter(|f| f.group == group);
        let from = previous.as_ref().map_or(1., |f| f.fraction(false));
        *fold = Some(Self {
            group,
            height: previous.map(|f| f.height).unwrap_or_default(),
            started: Instant::now(),
            from,
        });
    }
}

fn find_host<'a>(sections: &'a [Section], alias: &str) -> Option<&'a Snapshot> {
    sections
        .iter()
        .flat_map(|s| &s.hosts)
        .find(|h| h.alias == alias)
}

fn cards_width(width: f32) -> f32 {
    (width - 48.).min(1760.)
}

const GROUP_HEIGHT: f32 = 30.;
const HEADING_HEIGHT: f32 = 22.;

impl Fleetop {
    pub(super) fn dashboard(
        &self,
        width: f32,
        filter: &Filter,
        tile_progress: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = palette(cx);
        let cards_width = cards_width(width);
        let reorder = &self.motion.reorder;
        let pin_zone = reorder.dragging()
            && self
                .sessions
                .sections()
                .iter()
                .any(|s| s.name == PINNED && s.hosts.is_empty());
        let overview = self.layout.mode == crate::settings::Mode::Overview;
        let chrome = 1. - tile_progress;
        let cpu = self.layout.cpu_view();
        let tiled = self.peek.tiled();
        let users = !cpu && self.layout.users_view && !tiled;
        let heading_gap = if overview { 8. } else { 10. };
        let group_gap = if overview { 12. } else { 14. };
        let padding = if overview { 14. } else { 20. };
        // Everything that folds away on the way to a peek.
        let mut folding = HEADING_HEIGHT + heading_gap + group_gap;
        let heading = row()
            .h(dp(HEADING_HEIGHT * chrome))
            .overflow_hidden()
            .opacity(chrome)
            .mb(dp(heading_gap * chrome))
            .gap(dp(8.))
            .text_color(rgb(p.muted))
            .text_size(dp(11.))
            .when(cpu, |r| {
                r.child(
                    div()
                        .text_size(dp(14.))
                        .text_color(rgb(p.text))
                        .font_weight(FontWeight::BOLD)
                        .child("Servers"),
                )
                .child(div().flex_1())
                .child(super::cpu::legend(overview, p))
            })
            .when(!cpu, |r| {
                r.children(
                    [(false, "Servers"), (true, "Users")].map(|(target, label)| {
                        div()
                            .id(label)
                            .cursor_pointer()
                            .text_size(dp(14.))
                            .font_weight(FontWeight::BOLD)
                            .when(users == target, |tab| tab.text_color(rgb(p.text)))
                            .hover(move |tab| tab.text_color(rgb(p.text)))
                            .child(label)
                            .on_click(cx.listener(move |app, _, _, cx| {
                                if app.layout.users_view != target {
                                    app.selection.clear();
                                    app.overlays.cards_rebuilt();
                                    app.layout.users_view = target;
                                    app.layout.save();
                                    cx.notify();
                                }
                            }))
                    }),
                )
            })
            .when(!cpu && !users, |heading| {
                heading.child(self.filter_heading(cx))
            })
            .when(!cpu && !users && overview && width >= 465., |heading| {
                heading
                    .child(cards::ring(p).size(dp(9.)))
                    .child("Free")
                    .child(super::dot(p.mine).ml(dp(4.)))
                    .child("You")
                    .child(super::dot(p.users[1]).ml(dp(4.)))
                    .child("Others")
            })
            .when(!cpu && !users && !overview && width >= 590., |heading| {
                heading
                    .child(
                        div()
                            .w(dp(18.))
                            .h(dp(10.))
                            .rounded(dp(3.))
                            .border_1()
                            .border_color(rgb(p.mine))
                            .bg(rgb(p.highlight)),
                    )
                    .child("Your processes")
                    .child(
                        track(10., p)
                            .ml(dp(8.))
                            .w(dp(18.))
                            .child(segment(0.5, p.users[1]))
                            .child(segment(0.5, p.users[0])),
                    )
                    .child("Others")
                    .child(
                        div()
                            .ml(dp(8.))
                            .w(dp(18.))
                            .h(dp(10.))
                            .rounded(dp(3.))
                            .border_1()
                            .border_dashed()
                            .border_color(rgb(p.muted)),
                    )
                    .child("Idle")
            });
        let mut content = div()
            .relative()
            .w(dp(cards_width))
            .when_some(self.motion.switch_remaining(), |view, remaining| {
                view.top(dp(6. * remaining)).opacity(1. - remaining)
            })
            .pt(dp(padding))
            // The gap below the last group is enough in a peek.
            .pb(dp(padding - group_gap * tile_progress))
            .child(heading.when(pin_zone, |row| {
                row.relative().child(reorder.measure(PINNED.into())).child(
                    div()
                        .rounded(dp(5.))
                        .border_1()
                        .border_dashed()
                        .border_color(rgb(p.muted))
                        .px(dp(8.))
                        .child(PINNED),
                )
            }))
            .when(!cpu && !users && self.filters.open && !tiled, |body| {
                body.child(self.filter_panel(cx))
            })
            .children(self.layout.error.clone())
            .children(self.sessions.error.clone());
        if users {
            return div()
                .id("users-dashboard")
                .flex_1()
                .min_h_0()
                .overflow_scroll()
                .px(dp((width - cards_width) / 2.))
                .child(content.child(self.user_table(cards_width, cx)));
        }
        let show_empty_groups = !filter.active()
            && self.sessions.sections().iter().any(|s| {
                !s.hosts.is_empty() || !matches!(s.name.as_str(), "Hosts" | PINNED | UNREACHABLE)
            });
        let columns = ((cards_width + 8.) / (194. + 8.)).floor().max(1.) as u16;
        let mut cards = cards::Cards::new(cards_width, columns, self);
        let mut found = false;
        for (index, section) in self.sessions.sections().iter().enumerate() {
            let (collapsed, mut hosts) = filter.section(section, &self.layout);
            let collapsed = collapsed && !reorder.expanded(&section.name);
            reorder.preview(section, &mut hosts, self.sessions.sections());
            if hosts.is_empty()
                && (!show_empty_groups
                    || (section.name == PINNED && (!reorder.dragging() || pin_zone)))
            {
                continue;
            }
            found = true;
            // A group without cards leaves nothing behind in a peek.
            let bare = collapsed || (hosts.is_empty() && !reorder.dragging());
            folding += GROUP_HEIGHT;
            let mut above = if overview { 6. } else { 8. };
            let mut below = if overview { 4. } else { 6. };
            let mut gap = group_gap;
            if bare {
                folding += gap + if collapsed { 0. } else { above + below };
                above *= chrome;
                below *= chrome;
                gap *= chrome;
            }
            let group = section.name.clone();
            let fold = self
                .motion
                .fold
                .as_ref()
                .filter(|f| !filter.active() && f.group == group);
            let height = fold.map(|f| f.height.clone()).unwrap_or_default();
            let measure = height.clone();
            let fraction = fold.map(|f| f.fraction(collapsed));
            let from = fraction.unwrap_or(if collapsed { 0. } else { 1. });
            let chevron = if collapsed {
                IconName::ChevronRight
            } else {
                IconName::ChevronDown
            };
            let totals = fleetop_core::summary::filtered_totals(
                hosts.iter().copied(),
                &filter.criteria.devices,
            );
            let crate::app::Counts { devices, free, .. } = totals.nvidia();
            let header = row()
                .id(("section", index))
                .gap(dp(8.))
                .h(dp(GROUP_HEIGHT * chrome))
                .overflow_hidden()
                .opacity(chrome)
                .text_size(dp(12.))
                .text_color(rgb(p.secondary))
                .font_weight(FontWeight::SEMIBOLD)
                .when(!filter.active(), |header| {
                    header
                        .cursor_pointer()
                        .hover(move |h| h.text_color(rgb(p.text)))
                        .child(Icon::new(chevron).size(dp(14.)))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.motion.fold = Some(Fold {
                                group: group.clone(),
                                height: height.clone(),
                                started: Instant::now(),
                                from,
                            });
                            app.edit_layout(|layout| layout.toggle(&group), cx);
                        }))
                })
                .child(div().truncate().child(section.name.clone()))
                .child(
                    div()
                        .rounded_full()
                        .bg(rgb(p.raised))
                        .px(dp(6.))
                        .text_color(rgb(p.muted))
                        .text_size(dp(10.5))
                        .child(hosts.len().to_string()),
                )
                .when(cpu && totals.online > 0, |r| {
                    r.child(
                        div()
                            .text_color(rgb(p.muted))
                            .text_size(dp(11.))
                            .child(super::cpu::summary(hosts.iter().copied())),
                    )
                })
                .when(!cpu && !totals.nvidia_only() && width >= 500., |header| {
                    header.child(super::titlebar::vendor_summary(&totals, width < 850.))
                })
                .when(!cpu && totals.nvidia_only() && devices > 0, |header| {
                    header.child(
                        div()
                            .font_family(super::MONO)
                            .text_size(dp(11.))
                            .text_color(rgb(p.muted))
                            .child(format!("{free} / {devices} free")),
                    )
                })
                .child(div().flex_1().h(px(1.)).bg(rgb(p.line)))
                .when(
                    !matches!(section.name.as_str(), PINNED | UNREACHABLE),
                    |header| header.child(super::organize::group_menu(&section.name, cx)),
                )
                .when(
                    section.name == UNREACHABLE && self.sessions.can_retry_any(),
                    |header| {
                        header.child(
                            Button::new("reconnect-all")
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::RefreshCw).size(dp(13.)))
                                .label("Reconnect all")
                                .on_click(cx.listener(|app, _, _, cx| {
                                    cx.stop_propagation();
                                    app.retry_all(cx);
                                })),
                        )
                    },
                );
            content = content.child(
                div()
                    .relative()
                    .child(reorder.measure(section.name.clone()))
                    .mb(dp(gap))
                    .when(chrome > 0., |section| section.child(header))
                    .when(!collapsed || fold.is_some(), |body| {
                        // Clip a naturally sized grid so wrapping and card origins stay stable.
                        let clip = div().when_some(fraction, |d, f| {
                            d.overflow_hidden().h(measure.get() * f).opacity(f)
                        });
                        body.child(
                            clip.child(
                                div()
                                    .relative()
                                    .child(
                                        canvas(
                                            move |bounds, _, _| measure.set(bounds.size.height),
                                            |_, _, _, _| {},
                                        )
                                        .absolute()
                                        .inset_0(),
                                    )
                                    .when(overview, |grid| {
                                        grid.grid()
                                            .grid_cols(columns)
                                            .gap(dp(8.))
                                            .pt(dp(above))
                                            .pb(dp(below))
                                    })
                                    .when(cpu && !overview, |grid| {
                                        let count =
                                            ((cards_width + 12.) / 333.).floor().max(1.) as u16;
                                        grid.grid()
                                            .grid_cols(count)
                                            .gap(dp(12.))
                                            .pt(dp(above))
                                            .pb(dp(below))
                                    })
                                    .when(!cpu && !overview, |grid| {
                                        grid.flex()
                                            .flex_wrap()
                                            .gap(dp(12.))
                                            .pt(dp(above))
                                            .pb(dp(below))
                                    })
                                    .when(hosts.is_empty() && reorder.dragging(), |grid| {
                                        grid.child(
                                            div()
                                                .h(dp(54.))
                                                .w_full()
                                                .rounded(dp(10.))
                                                .border_1()
                                                .border_dashed()
                                                .border_color(rgb(p.line)),
                                        )
                                    })
                                    .children(hosts.into_iter().map(|host| {
                                        let focus = glide::card_focus(&host.alias, window, cx);
                                        reorder.glide(host, focus.clone(), || {
                                            cards.card(host, &focus, self, window, cx)
                                        })
                                    })),
                            ),
                        )
                    }),
            );
        }
        div()
            .id("dashboard")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&reorder.scroll)
            .px(dp((width - cards_width) / 2.))
            .child({
                let content = content.when(!found, |c| {
                    c.child(div().text_color(rgb(p.muted)).child("No matching hosts"))
                });
                if tiled && self.staged(window) {
                    super::fit_peek(Part::Grid, content, folding * chrome, cx)
                } else {
                    content
                }
            })
    }
}
