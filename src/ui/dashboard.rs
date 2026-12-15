mod gpu_cell;
mod host_card;
mod layout;
mod organize;

pub(super) use gpu_cell::color;
pub(super) use host_card::{memory, percent, segment, track};

use gpui_kit::{assets::IconName, component::Icon, prelude::*, *};

use super::{LINE, MINE, MUTED, SECONDARY, TEXT, row};
use crate::{
    app::{Fleetop, Section},
    model::Snapshot,
    settings::Layout,
};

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
                || contains(&host.ssh_user)
                || host.logged_in.iter().flatten().any(|user| contains(user))
                || host.processes.iter().flatten().any(|job| {
                    job.user.as_deref().is_some_and(contains)
                        || job.command.as_deref().is_some_and(contains)
                })
                || host.gpus.iter().any(|gpu| {
                    contains(&gpu.model)
                        || gpu.allocations.iter().flatten().any(|a| contains(&a.user))
                })
                || (query == "you" && host.mine() > 0)
        })
        .collect();
    (false, hosts)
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
            let (collapsed, hosts) = filtered(section, &self.layout, &query);
            if hosts.is_empty() && !show_empty_groups {
                continue;
            }
            found = true;
            let group = section.name.clone();
            let chevron = if collapsed {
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
                .text_size(px(12.))
                .text_color(rgb(SECONDARY))
                .font_weight(FontWeight::SEMIBOLD)
                .when(query.is_empty(), |header| {
                    header
                        .cursor_pointer()
                        .hover(|h| h.text_color(rgb(TEXT)))
                        .child(Icon::new(chevron).size(px(14.)))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.edit_layout(|layout| layout.toggle(&group), cx);
                        }))
                })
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
                .child(div().flex_1().h(px(1.)).bg(rgb(LINE)));
            let header = organize::drop_target(header, &section.name, None, cx);
            content = content.child(div().mb(px(14.)).child(header).when(!collapsed, |body| {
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
            }));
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

#[cfg(test)]
mod tests {
    use super::filtered;

    #[test]
    fn filtering_reveals_jobs_without_changing_order_or_collapse() {
        let mut section = crate::samples::fleet().remove(0);
        section.collapsed = true;
        let mut layout = crate::settings::Layout::default();
        layout.rename("titan", "Studio");
        for query in ["titan", "studio", "ehansen", "--output /home/ehansen"] {
            let (collapsed, hosts) = filtered(&section, &layout, query);
            assert!(!collapsed);
            assert_eq!(hosts.len(), 1);
            assert_eq!(hosts[0].alias, "titan");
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
