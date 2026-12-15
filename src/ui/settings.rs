use std::sync::Arc;

use gpui_kit::{
    assets::IconName,
    component::{
        Icon, Sizable,
        button::{Button, ButtonVariants},
        setting::{SettingField, SettingGroup, SettingItem, SettingPage, Settings},
    },
    prelude::*,
    *,
};

use super::{Colors, palette, row, titlebar::LOGO};
use crate::{app::Fleetop, settings::Appearance};

impl Fleetop {
    pub(crate) fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.take().is_some() {
            // Esc only reaches the app through a focused element.
            if let Some(detail) = &self.detail {
                window.focus(&detail.focus, cx);
            }
        } else {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            self.settings = Some(focus);
        }
        cx.notify();
    }

    pub(super) fn settings_layer(&self, cx: &Context<Self>) -> Option<Div> {
        let focus = self.settings.as_ref()?;
        let p = palette(cx);
        let view = cx.weak_entity();
        let back = row()
            .id("close-settings")
            .gap(px(7.))
            .h(px(28.))
            .cursor_pointer()
            .text_color(rgb(p.secondary))
            .hover(move |d| d.text_color(rgb(p.text)))
            .child(Icon::new(IconName::ArrowLeft).size(px(15.)))
            .child("All servers")
            .child(
                div()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(p.line))
                    .px(px(4.))
                    .text_size(px(11.))
                    .child("Esc"),
            )
            .on_click(cx.listener(|app, _, window, cx| app.toggle_settings(window, cx)));
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .track_focus(focus)
                .flex()
                .flex_col()
                .bg(rgb(p.bg))
                .child(row().flex_shrink_0().px(px(16.)).py(px(8.)).child(back))
                .child(
                    div().flex_1().min_h_0().child(
                        Settings::new("settings")
                            .searchable(false)
                            .page(appearance(view))
                            .page(about(self.updates.clone())),
                    ),
                ),
        )
    }
}

fn segmented<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &[(T, IconName, &'static str)],
    current: T,
    p: Colors,
    select: impl Fn(T, &mut Window, &mut App) + Clone + 'static,
) -> Div {
    row()
        .rounded(px(8.))
        .bg(rgb(p.panel))
        .border_1()
        .border_color(rgb(p.line))
        .children(
            options
                .iter()
                .enumerate()
                .map(|(i, &(value, icon, label))| {
                    let select = select.clone();
                    Button::new((id, i))
                        .ghost()
                        .small()
                        .icon(Icon::new(icon))
                        .label(label)
                        .when(value == current, |button| button.bg(rgb(p.line)))
                        .on_click(move |_, window, cx| select(value, window, cx))
                }),
        )
}

fn appearance(view: WeakEntity<Fleetop>) -> SettingPage {
    let theme = SettingField::render(move |_, _, cx| {
        let current = view
            .upgrade()
            .map_or(Appearance::default(), |app| app.read(cx).layout.theme);
        let view = view.clone();
        segmented(
            "theme",
            &[
                (Appearance::Light, IconName::Sun, "Light"),
                (Appearance::Dark, IconName::Moon, "Dark"),
                (Appearance::System, IconName::Monitor, "System"),
            ],
            current,
            palette(cx),
            move |mode, window, cx| {
                let _ = view.update(cx, |app, cx| {
                    app.edit_layout(|layout| layout.theme = mode, cx);
                    mode.apply(window, cx);
                });
            },
        )
    });
    SettingPage::new("Appearance")
        .icon(IconName::Palette)
        .resettable(false)
        .group(
            SettingGroup::new().item(
                SettingItem::new("Theme", theme)
                    .description("System follows the desktop light or dark mode."),
            ),
        )
}

fn about(updates: Entity<super::updates::Updates>) -> SettingPage {
    let header = SettingItem::render(|_, _, cx| {
        let p = palette(cx);
        row()
            .gap(px(14.))
            .child(img(Arc::clone(&LOGO)).size(px(44.)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Fleetop"),
                    )
                    .child(
                        div()
                            .text_color(rgb(p.secondary))
                            .child(concat!("Version ", env!("CARGO_PKG_VERSION"))),
                    ),
            )
    });
    let link = |label: &'static str, url: &'static str| {
        SettingField::render(move |_, _, _| {
            Button::new(label)
                .small()
                .outline()
                .icon(Icon::new(IconName::ExternalLink))
                .label(label)
                .on_click(move |_, _, cx| cx.open_url(url))
        })
    };
    SettingPage::new("About")
        .icon(IconName::Info)
        .resettable(false)
        .group(SettingGroup::new().item(header))
        .group(
            SettingGroup::new()
                .title("Updates")
                .item(SettingItem::render(move |_, _, _| updates.clone())),
        )
        .group(
            SettingGroup::new()
                .title("Links")
                .item(SettingItem::new(
                    "Source code",
                    link("GitHub", env!("CARGO_PKG_REPOSITORY")),
                ))
                .item(SettingItem::new(
                    "All releases",
                    link("Releases", crate::update::RELEASES),
                )),
        )
}
