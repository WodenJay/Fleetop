use std::sync::Arc;

use gpui_kit::{
    assets::IconName,
    component::{
        Icon, Sizable,
        button::Button,
        setting::{SettingField, SettingGroup, SettingItem, SettingPage},
    },
    prelude::*,
    *,
};

use crate::ui::{dp, palette, row, titlebar::LOGO, updates::Updates};

pub(super) fn page(updates: Entity<Updates>) -> SettingPage {
    let header = SettingItem::render(|_, _, cx| {
        let p = palette(cx);
        row()
            .gap(dp(14.))
            .child(img(Arc::clone(&LOGO)).size(dp(44.)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(dp(2.))
                    .child(
                        div()
                            .text_size(dp(16.))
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
