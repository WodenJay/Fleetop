mod gpu_cell;
mod host_card;
mod layout;
mod organize;

pub(super) use gpu_cell::{color, memory_segment};
pub(super) use host_card::{memory, percent, segment, track};

use gpui_kit::{assets::IconName, component::Icon, prelude::*, *};

use super::{palette, row};
use std::{cell::Cell, rc::Rc, time::Instant};

pub(super) struct Fold {
    group: String,
    height: Rc<Cell<Pixels>>,
    started: Instant,
    from: f32,
}

impl Fold {
    pub(super) fn active(&self) -> bool {
        self.started.elapsed().as_secs_f32() < 0.28
    }
}
use crate::{app::Fleetop, model::Snapshot};

fn matches(host: &Snapshot, query: &str) -> bool {
    query.is_empty()
        || host.alias.to_lowercase().contains(query)
        || host
            .gpus
            .iter()
            .flat_map(|gpu| gpu.allocations.iter().flatten())
            .any(|a| a.user.to_lowercase().contains(query))
}

impl Fleetop {
    pub(super) fn dashboard(&self, width: f32, cx: &Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let cards_width = (width - 48.).min(1760.);
        let query = self.search.read(cx).value().trim().to_lowercase();
        let heading = row()
            .mb(px(10.))
            .gap(px(8.))
            .text_color(rgb(p.muted))
            .text_size(px(11.))
            .child(
                div()
                    .text_color(rgb(p.text))
                    .font_weight(FontWeight::BOLD)
                    .text_size(px(14.))
                    .child("Servers"),
            )
            .child(div().flex_1())
            .child(
                div()
                    .w(px(18.))
                    .h(px(10.))
                    .rounded(px(3.))
                    .border_1()
                    .border_color(rgb(p.mine))
                    .bg(rgb(p.highlight)),
            )
            .child("Your processes")
            .child(
                host_card::track(10., p)
                    .ml(px(8.))
                    .w(px(18.))
                    .child(host_card::segment(0.5, p.users[1]))
                    .child(host_card::segment(0.5, p.users[0])),
            )
            .child("Others")
            .child(
                div()
                    .ml(px(8.))
                    .w(px(18.))
                    .h(px(10.))
                    .rounded(px(3.))
                    .border_1()
                    .border_dashed()
                    .border_color(rgb(p.muted)),
            )
            .child("Idle");
        let mut content = div()
            .w(px(cards_width))
            .pt(px(20.))
            .pb(px(110.))
            .child(heading)
            .children(self.layout_error.clone());
        let show_empty_groups =
            query.is_empty() && self.sections.iter().any(|s| !s.hosts.is_empty());
        let mut found = false;
        for (index, section) in self.sections.iter().enumerate() {
            let hosts = section
                .hosts
                .iter()
                .filter(|h| {
                    matches(h, &query)
                        || self
                            .layout
                            .display_name(&h.alias)
                            .to_lowercase()
                            .contains(&query)
                })
                .collect::<Vec<_>>();
            if hosts.is_empty() && !show_empty_groups {
                continue;
            }
            found = true;
            let group = section.name.clone();
            let fold = self.motion.fold.as_ref().filter(|f| f.group == group);
            let height = fold.map(|f| f.height.clone()).unwrap_or_default();
            let measure = height.clone();
            let fraction = fold.map(|f| {
                let t = (f.started.elapsed().as_secs_f32() / 0.28).min(1.);
                let target = if section.collapsed { 0. } else { 1. };
                target + (f.from - target) * (1. - t).powi(3)
            });
            let from = fraction.unwrap_or(if section.collapsed { 0. } else { 1. });
            let chevron = if section.collapsed {
                IconName::ChevronRight
            } else {
                IconName::ChevronDown
            };
            let devices: usize = hosts
                .iter()
                .filter(|host| host.live())
                .map(|host| host.gpus.len())
                .sum();
            let header = row()
                .id(("section", index))
                .gap(px(8.))
                .h(px(30.))
                .cursor_pointer()
                .text_size(px(12.))
                .text_color(rgb(p.secondary))
                .font_weight(FontWeight::SEMIBOLD)
                .hover(move |h| h.text_color(rgb(p.text)))
                .child(Icon::new(chevron).size(px(14.)))
                .child(div().truncate().child(section.name.clone()))
                .child(
                    div()
                        .rounded_full()
                        .bg(rgb(p.raised))
                        .px(px(6.))
                        .text_color(rgb(p.muted))
                        .text_size(px(10.5))
                        .child(hosts.len().to_string()),
                )
                .child(
                    div()
                        .font_family(super::MONO)
                        .text_size(px(11.))
                        .text_color(rgb(p.muted))
                        .child(format!(
                            "{devices} GPU{}",
                            if devices == 1 { "" } else { "s" }
                        )),
                )
                .child(div().flex_1().h(px(1.)).bg(rgb(p.line)))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.motion.fold = Some(Fold {
                        group: group.clone(),
                        height: height.clone(),
                        started: Instant::now(),
                        from,
                    });
                    app.edit_layout(|layout| layout.toggle(&group), cx);
                }));
            let header = organize::drop_target(header, &section.name, None, cx);
            content = content.child(div().mb(px(14.)).child(header).when(
                !section.collapsed || fold.is_some(),
                |body| {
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
                                .flex()
                                .flex_wrap()
                                .gap(px(12.))
                                .pt(px(8.))
                                .pb(px(6.))
                                .children(hosts.into_iter().map(|host| {
                                    host_card::card(host, cards_width, &section.name, self, cx)
                                })),
                        ),
                    )
                },
            ));
        }
        div()
            .id("dashboard")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px((width - cards_width) / 2.))
            .child(content.when(!found, |c| {
                c.child(div().text_color(rgb(p.muted)).child("No matching hosts"))
            }))
    }
}
