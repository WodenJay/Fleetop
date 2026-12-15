use std::time::Duration;

use gpui_kit::{
    assets::IconName,
    component::{
        Disableable, Icon, Sizable, TitleBar,
        button::{Button, ButtonVariants},
        input::Input,
    },
    prelude::*,
    *,
};

use super::{LINE, MINE, MONO, MUTED, ONLINE, PANEL, SECONDARY, TEXT, dot, row};
use crate::{app::Fleetop, settings::Appearance};

impl Fleetop {
    pub(super) fn titlebar(&self, width: f32, cx: &Context<Self>) -> impl IntoElement {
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
                        .child(dot(ONLINE).with_animation(
                            "pulse",
                            Animation::new(Duration::from_secs(1)).repeat(),
                            |dot, t| dot.opacity(1. - 0.55 * t),
                        ))
                        .child("LIVE"),
                )
            });
        let controls = row()
            .gap(px(6.))
            .child(
                div().w(px((width - 420.).clamp(90., 280.))).child(
                    Input::new(&self.search)
                        .small()
                        .cleanable(true)
                        .prefix(Icon::new(IconName::Search).small()),
                ),
            )
            .child(
                Button::new("hidden")
                    .ghost()
                    .small()
                    .icon(Icon::new(IconName::EyeOff))
                    .disabled(true),
            )
            .child(
                row()
                    .rounded(px(8.))
                    .bg(rgb(PANEL))
                    .border_1()
                    .border_color(rgb(LINE))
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
                                .when(self.layout.theme == mode, |button| button.bg(rgb(LINE)))
                                .on_click(cx.listener(move |app, _, window, cx| {
                                    app.edit_layout(|layout| layout.theme = mode, cx);
                                    mode.apply(window, cx);
                                }))
                        }),
                    ),
            );
        TitleBar::new()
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
                    .when(width > 1000., |bar| bar.child(self.summary()))
                    .child(div().flex_1())
                    .child(controls),
            )
    }

    fn summary(&self) -> Div {
        let hosts = self.sections.iter().flat_map(|s| &s.hosts);
        let unreachable = hosts.clone().filter(|h| h.failure.is_some()).count();
        let hosts = hosts.filter(|h| h.live());
        let online = hosts.clone().count();
        let devices: usize = hosts.clone().map(|h| h.gpus.len()).sum();
        let mine: usize = hosts.map(|h| h.mine()).sum();
        row()
            .text_size(px(12.5))
            .text_color(rgb(SECONDARY))
            .gap(px(8.))
            .children(
                [
                    (online, "hosts online"),
                    (devices, "GPUs"),
                    (mine, "in use by you"),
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
