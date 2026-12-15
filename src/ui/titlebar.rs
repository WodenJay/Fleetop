use std::{
    sync::{Arc, LazyLock},
    time::Duration,
};

use gpui_kit::{
    assets::IconName,
    component::{
        Icon, Sizable, TitleBar,
        button::{Button, ButtonVariants},
        input::Input,
        menu::{DropdownMenu, PopupMenuItem},
    },
    prelude::*,
    *,
};

use super::{Colors, MONO, dot, palette, row};
use crate::{
    app::{Fleetop, Totals},
    settings::Appearance,
};

static LOGO: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        include_bytes!("../../docs/assets/icon-72.png").to_vec(),
    ))
});

impl Fleetop {
    pub(super) fn titlebar(&self, width: f32, cx: &Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let totals = crate::app::totals(self.sessions.sections());
        let live = totals.online > 0;
        let inline = width > 1220.;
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
            .child(img(Arc::clone(&LOGO)).size(px(24.)))
            .when(width > 550., |bar| bar.child("Fleetop"))
            .when(width > 600., |bar| {
                bar.child(
                    row()
                        .gap(px(6.))
                        .rounded_full()
                        .bg(rgb(p.raised))
                        .px(px(8.))
                        .h(px(19.))
                        .text_color(rgb(p.secondary))
                        .text_size(px(10.))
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
        let updates = div()
            .relative()
            .child(
                Button::new("updates")
                    .ghost()
                    .small()
                    .icon(Icon::new(IconName::Download))
                    .tooltip("Check for updates")
                    .on_click(cx.listener(|app, _, window, cx| {
                        app.updates
                            .update(cx, |updates, cx| updates.open(window, cx));
                    })),
            )
            .when(self.updates.read(cx).available(), |button| {
                button.child(dot(p.online).absolute().top_0().right_0())
            });
        let controls = row()
            // Windows treats unoccluded title bar content as a drag area and swallows clicks.
            .occlude()
            .gap(px(4.))
            .child(updates)
            .child(
                div().w(px((width - 455.).clamp(70., 280.))).child(
                    Input::new(&self.search)
                        .small()
                        .cleanable(true)
                        .when(
                            width >= 700. && self.search.read(cx).value().is_empty(),
                            |input| {
                                input.suffix(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(rgb(p.muted))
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
                    .bg(rgb(p.panel))
                    .border_1()
                    .border_color(rgb(p.line))
                    .children(
                        [
                            (Appearance::Light, IconName::Sun, "Light"),
                            (Appearance::Dark, IconName::Moon, "Dark"),
                            (Appearance::System, IconName::Monitor, "System"),
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(i, (mode, name, label))| {
                            Button::new(("theme", i))
                                .ghost()
                                .small()
                                .icon(Icon::new(name))
                                .tooltip(label)
                                .when(self.layout.theme == mode, |button| button.bg(rgb(p.line)))
                                .on_click(cx.listener(move |app, _, window, cx| {
                                    app.edit_layout(|layout| layout.theme = mode, cx);
                                    mode.apply(window, cx);
                                }))
                        }),
                    ),
            );
        let bar = TitleBar::new()
            .h(px(50.))
            .bg(rgb(p.title))
            .border_b_1()
            .border_color(rgb(p.line))
            .child(
                row()
                    .flex_1()
                    .px(px(10.))
                    .gap(px(if width > 550. { 16. } else { 4. }))
                    .whitespace_nowrap()
                    .child(brand)
                    .when(inline, |bar| bar.child(Self::summary(totals, false, p)))
                    .child(div().flex_1())
                    .child(controls),
            );
        div().flex_shrink_0().child(bar).when(!inline, |view| {
            view.child(
                Self::summary(totals, width <= 600., p)
                    .justify_center()
                    .h(px(30.)),
            )
        })
    }

    fn summary(
        Totals {
            online,
            devices,
            mine,
            unreachable,
        }: Totals,
        compact: bool,
        p: Colors,
    ) -> Div {
        row()
            .text_size(px(12.5))
            .text_color(rgb(p.secondary))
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
                            r.child(div().text_color(rgb(p.muted)).mr(px(4.)).child("·"))
                        })
                        .when(i == 2, |r| r.child(dot(p.mine)))
                        .child(
                            div()
                                .font_family(MONO)
                                .text_color(rgb(if i == 2 { p.mine } else { p.text }))
                                .child(count.to_string()),
                        )
                        .child(label)
                }),
            )
    }
}
