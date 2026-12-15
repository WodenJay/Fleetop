use std::time::Duration;

use gpui_kit::{
    assets::IconName,
    component::{
        Disableable, Icon, Sizable, TitleBar,
        button::{Button, ButtonVariants},
        input::Input,
        menu::{DropdownMenu, PopupMenuItem},
    },
    prelude::*,
    *,
};

use super::{LINE, MINE, MONO, MUTED, ONLINE, PANEL, SECONDARY, TEXT, dot, row};
use crate::app::Fleetop;

impl Fleetop {
    pub(super) fn titlebar(&self, width: f32, cx: &Context<Self>) -> impl IntoElement {
        let totals = crate::app::totals(&self.sections);
        let live = totals[0] > 0;
        let inline = width > 1180.;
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
            .gap(px(9.))
            .text_size(px(13.5))
            .font_weight(FontWeight::SEMIBOLD)
            .child(
                Icon::new(IconName::LayoutGrid)
                    .text_color(rgb(MINE))
                    .size(px(18.)),
            )
            .child("Fleetop")
            .when(width > 600., |bar| {
                bar.child(
                    row()
                        .gap(px(6.))
                        .rounded_full()
                        .bg(rgb(0x1a1b20))
                        .px(px(8.))
                        .h(px(19.))
                        .text_color(rgb(SECONDARY))
                        .text_size(px(10.))
                        .when(live, |badge| {
                            badge.child(dot(ONLINE).with_animation(
                                "pulse",
                                Animation::new(Duration::from_secs(1)).repeat(),
                                |dot, t| dot.opacity(1. - 0.55 * t),
                            ))
                        })
                        .when(!live, |badge| badge.child(dot(MUTED)))
                        .child(if live { "LIVE" } else { "OFFLINE" }),
                )
            });
        let controls = row()
            .gap(px(6.))
            .child(
                div().w(px((width - 420.).clamp(90., 280.))).child(
                    Input::new(&self.search)
                        .small()
                        .cleanable(true)
                        .when(
                            width >= 700. && self.search.read(cx).value().is_empty(),
                            |input| {
                                input.suffix(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(rgb(MUTED))
                                        .child("Ctrl K"),
                                )
                            },
                        )
                        .prefix(Icon::new(IconName::Search).small()),
                ),
            )
            .when(!hidden.is_empty(), |bar| {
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
            .child(
                row()
                    .rounded(px(8.))
                    .bg(rgb(PANEL))
                    .border_1()
                    .border_color(rgb(LINE))
                    .children(
                        [IconName::Sun, IconName::Moon, IconName::Monitor]
                            .into_iter()
                            .enumerate()
                            .map(|(i, name)| {
                                Button::new(("theme", i))
                                    .ghost()
                                    .small()
                                    .icon(Icon::new(name))
                                    .disabled(true)
                                    .when(i == 1, |button| button.bg(rgb(LINE)))
                            }),
                    ),
            );
        let bar = TitleBar::new()
            .h(px(50.))
            .bg(rgb(0x0e0f12))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(
                row()
                    .flex_1()
                    .px(px(10.))
                    .gap(px(16.))
                    .whitespace_nowrap()
                    .child(brand)
                    .when(inline, |bar| bar.child(Self::summary(totals, false)))
                    .child(div().flex_1())
                    .child(controls),
            );
        div().flex_shrink_0().child(bar).when(!inline, |view| {
            view.child(
                Self::summary(totals, width <= 600.)
                    .justify_center()
                    .h(px(30.)),
            )
        })
    }

    fn summary([online, devices, mine, unreachable]: [usize; 4], compact: bool) -> Div {
        row()
            .text_size(px(12.5))
            .text_color(rgb(SECONDARY))
            .gap(px(8.))
            .children(
                [
                    (online, if compact { "online" } else { "hosts online" }),
                    (devices, "GPUs"),
                    (mine, if compact { "yours" } else { "in use by you" }),
                    (unreachable, "unreachable"),
                ]
                .into_iter()
                .enumerate()
                .map(|(i, (count, label))| {
                    row()
                        .gap(px(4.))
                        .when(i > 0, |r| {
                            r.child(div().text_color(rgb(MUTED)).mr(px(4.)).child("·"))
                        })
                        .when(i == 2, |r| r.child(dot(MINE)))
                        .child(
                            div()
                                .font_family(MONO)
                                .text_color(rgb(TEXT))
                                .child(count.to_string()),
                        )
                        .child(label)
                }),
            )
    }
}
