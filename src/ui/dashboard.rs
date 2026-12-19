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
    metrics::{segment, track},
    palette, row,
};
use crate::{
    app::Fleetop,
    model::Snapshot,
    settings::{Layout, PINNED, Section, UNREACHABLE},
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

fn filtered<'a>(section: &'a Section, layout: &Layout, query: &str) -> (bool, Vec<&'a Snapshot>) {
    if query.is_empty() {
        return (section.collapsed, section.hosts.iter().collect());
    }
    let contains = |value: &str| value.to_lowercase().contains(query);
    let hosts = section
        .hosts
        .iter()
        .filter(|host| {
            contains(&host.alias)
                || contains(layout.display_name(&host.alias))
                || host.processes.iter().flatten().any(|job| {
                    job.user.as_deref().is_some_and(contains)
                        || job.command.as_deref().is_some_and(contains)
                })
                || host.gpus.iter().any(|gpu| {
                    contains(&gpu.model)
                        || gpu.allocations.iter().flatten().any(|a| contains(&a.user))
                })
                || (query == "you" && host.gpus_used_by_login() > 0)
        })
        .collect();
    (false, hosts)
}

pub(super) fn card_visible(
    sections: &[Section],
    layout: &Layout,
    query: &str,
    alias: &str,
) -> bool {
    visible_cards(sections, layout, query).contains(&alias)
}

/// Aliases of the cards the dashboard shows, in display order.
pub(super) fn visible_cards<'a>(
    sections: &'a [Section],
    layout: &Layout,
    query: &str,
) -> Vec<&'a str> {
    sections
        .iter()
        .flat_map(|section| {
            let (collapsed, hosts) = filtered(section, layout, query);
            if collapsed { vec![] } else { hosts }
        })
        .map(|host| host.alias.as_str())
        .collect()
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

fn heading_gap(overview: bool) -> f32 {
    if overview { 8. } else { 10. }
}

impl Fleetop {
    /// Chrome that tiling removes above `bottom`, so the bottom card stays at the edge.
    pub(super) fn dashboard_chrome(&self, bottom: Pixels) -> f32 {
        let groups = self.motion.reorder.groups_above(bottom);
        HEADING_HEIGHT
            + heading_gap(self.layout.mode == crate::settings::Mode::Overview)
            + GROUP_HEIGHT * groups as f32
    }

    pub(super) fn dashboard(
        &self,
        width: f32,
        query: &str,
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
        let heading = row()
            .h(dp(HEADING_HEIGHT * chrome))
            .overflow_hidden()
            .opacity(chrome)
            .mb(dp(heading_gap(overview) * chrome))
            .gap(dp(8.))
            .text_color(rgb(p.muted))
            .text_size(dp(11.))
            .child(
                div()
                    .text_color(rgb(p.text))
                    .font_weight(FontWeight::BOLD)
                    .text_size(dp(14.))
                    .child("Servers"),
            )
            .child(div().flex_1())
            .when(overview, |heading| {
                heading
                    .child(cards::ring(p).size(dp(9.)))
                    .child("Free")
                    .child(super::dot(p.mine).ml(dp(4.)))
                    .child("You")
                    .child(super::dot(p.users[1]).ml(dp(4.)))
                    .child("Others")
            })
            .when(!overview, |heading| {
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
            .w(dp(cards_width))
            .when_some(self.motion.switch_remaining(), |view, remaining| {
                view.relative()
                    .top(dp(6. * remaining))
                    .opacity(1. - remaining)
            })
            .py(dp(if overview { 14. } else { 20. }))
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
            .children(self.layout.error.clone());
        let show_empty_groups =
            query.is_empty() && self.sessions.sections().iter().any(|s| !s.hosts.is_empty());
        let columns = ((cards_width + 8.) / (194. + 8.)).floor().max(1.) as u16;
        let mut cards = cards::Cards::new(cards_width, columns, self);
        let mut found = false;
        for (index, section) in self.sessions.sections().iter().enumerate() {
            let (collapsed, mut hosts) = filtered(section, &self.layout, query);
            let collapsed = collapsed && !reorder.expanded(&section.name);
            reorder.preview(section, &mut hosts, self.sessions.sections());
            if hosts.is_empty()
                && (!show_empty_groups
                    || (section.name == PINNED && (!reorder.dragging() || pin_zone)))
            {
                continue;
            }
            found = true;
            let group = section.name.clone();
            let fold = self
                .motion
                .fold
                .as_ref()
                .filter(|f| query.is_empty() && f.group == group);
            let height = fold.map(|f| f.height.clone()).unwrap_or_default();
            let measure = height.clone();
            let fraction = fold.map(|f| f.fraction(collapsed));
            let from = fraction.unwrap_or(if collapsed { 0. } else { 1. });
            let chevron = if collapsed {
                IconName::ChevronRight
            } else {
                IconName::ChevronDown
            };
            let crate::app::Totals { devices, free, .. } =
                crate::app::host_totals(hosts.iter().copied());
            let header = row()
                .id(("section", index))
                .gap(dp(8.))
                .h(dp(GROUP_HEIGHT * chrome))
                .overflow_hidden()
                .opacity(chrome)
                .text_size(dp(12.))
                .text_color(rgb(p.secondary))
                .font_weight(FontWeight::SEMIBOLD)
                .when(query.is_empty(), |header| {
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
                .when(devices > 0, |header| {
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
                    .mb(dp(if overview { 12. } else { 14. }))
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
                                            .pt(dp(6.))
                                            .pb(dp(4.))
                                    })
                                    .when(!overview, |grid| {
                                        grid.flex().flex_wrap().gap(dp(12.)).pt(dp(8.)).pb(dp(6.))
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
            .when(chrome > 0., |d| {
                d.overflow_y_scroll().track_scroll(&reorder.scroll)
            })
            .when(chrome == 0., |d| d.overflow_hidden())
            .px(dp((width - cards_width) / 2.))
            .child(
                content
                    .when(chrome == 0., |c| {
                        c.relative().top(reorder.scroll.offset().y)
                    })
                    .when(!found, |c| {
                        c.child(div().text_color(rgb(p.muted)).child("No matching hosts"))
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::filtered;

    #[test]
    fn return_target_follows_recovery_and_live_search_results() {
        let mut layout = crate::settings::Layout::default();
        layout.toggle("Lab");
        layout.place("titan", "Lab", None);
        let mut host = crate::test_support::section().hosts.pop().unwrap();
        host.fail("offline".into());
        let sections = layout.regroup(vec![host]);
        assert!(super::card_visible(&sections, &layout, "", "titan"));
        let mut sections = layout.regroup(crate::test_support::section().hosts);
        assert!(!super::card_visible(&sections, &layout, "", "titan"));
        assert!(super::card_visible(&sections, &layout, "--output", "titan"));
        sections[1].hosts[0].processes = None;
        assert!(!super::card_visible(
            &sections, &layout, "--output", "titan"
        ));
        assert!(sections[1].collapsed);
    }

    #[test]
    fn search_follows_renames_without_regrouping() {
        let mut layout = crate::settings::Layout::default();
        let sections = layout.regroup(crate::test_support::section().hosts);
        let matches =
            |layout: &super::Layout| super::card_visible(&sections, layout, "studio", "titan");
        assert!(!matches(&layout));
        layout.rename("titan", "Studio");
        assert!(matches(&layout));
        layout.rename("titan", "");
        assert!(!matches(&layout));
    }

    #[test]
    fn filtering_reveals_jobs_without_changing_order_or_collapse() {
        let mut section = crate::test_support::section();
        section.collapsed = true;
        let mut layout = crate::settings::Layout::default();
        layout.rename("titan", "Studio");
        for query in ["titan", "studio", "ehansen", "--output /home/ehansen"] {
            let (collapsed, hosts) = filtered(&section, &layout, query);
            assert!(!collapsed);
            assert_eq!(hosts.len(), 1);
            assert_eq!(hosts[0].alias, "titan");
        }
        for query in ["you", "lee", "a100"] {
            assert_eq!(filtered(&section, &layout, query).1.len(), 1);
        }
        section.hosts[1].ssh_user = "visitor".into();
        section.hosts[1].logged_in = Some(vec!["admin".into()]);
        for query in ["visitor", "admin"] {
            assert!(filtered(&section, &layout, query).1.is_empty());
        }
        section.hosts[1].processes = None;
        assert!(
            filtered(&section, &layout, "--output /home/ehansen")
                .1
                .is_empty()
        );
        let (collapsed, hosts) = filtered(&section, &layout, "");
        assert!(collapsed);
        assert_eq!(hosts[0].alias, "lab-a100-01");
        assert_eq!(hosts[1].alias, "titan");
    }
}
