mod gpu_cell;
mod host_card;
mod layout;
mod organize;

pub(super) use gpu_cell::color;
pub(super) use host_card::{memory, percent, segment, track};

use gpui_kit::{assets::IconName, component::Icon, prelude::*, *};

use super::{LINE, MINE, MUTED, SECONDARY, TEXT, row};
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
        let cards_width = (width - 48.).min(1760.);
        let query = self.search.read(cx).value().trim().to_lowercase();
        let heading = row()
            .mb(px(10.))
            .gap(px(8.))
            .text_color(rgb(MUTED))
            .text_size(px(11.))
            .child(
                div()
                    .text_color(rgb(TEXT))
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
                    .border_color(rgb(MINE))
                    .bg(rgb(0x232537)),
            )
            .child("Your processes")
            .child(
                host_card::track(10.)
                    .ml(px(8.))
                    .w(px(18.))
                    .child(host_card::segment(0.5, 0xf2ae78))
                    .child(host_card::segment(0.5, 0x61c6b3)),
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
                    .border_color(rgb(MUTED)),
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
                .text_color(rgb(SECONDARY))
                .font_weight(FontWeight::SEMIBOLD)
                .hover(|h| h.text_color(rgb(TEXT)))
                .child(Icon::new(chevron).size(px(14.)))
                .child(div().truncate().child(section.name.clone()))
                .child(
                    div()
                        .rounded_full()
                        .bg(rgb(0x191b20))
                        .px(px(6.))
                        .text_color(rgb(MUTED))
                        .text_size(px(10.5))
                        .child(hosts.len().to_string()),
                )
                .child(
                    div()
                        .font_family(super::MONO)
                        .text_size(px(11.))
                        .text_color(rgb(MUTED))
                        .child(format!(
                            "{devices} GPU{}",
                            if devices == 1 { "" } else { "s" }
                        )),
                )
                .child(div().flex_1().h(px(1.)).bg(rgb(LINE)))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.edit_layout(|layout| layout.toggle(&group), cx);
                }));
            let header = organize::drop_target(header, &section.name, None, cx);
            content = content.child(div().mb(px(14.)).child(header).when(
                !section.collapsed,
                |body| {
                    body.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(12.))
                            .pt(px(8.))
                            .pb(px(6.))
                            .children(hosts.into_iter().map(|host| {
                                host_card::card(host, cards_width, &section.name, self, cx)
                            })),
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
                c.child(div().text_color(rgb(MUTED)).child("No matching hosts"))
            }))
    }
}
