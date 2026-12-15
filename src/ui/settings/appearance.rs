use gpui_kit::{
    WeakEntity,
    assets::IconName,
    component::setting::{SettingGroup, SettingItem, SettingPage},
};

use super::choice;
use crate::{
    app::Fleetop,
    settings::{Appearance, Scale},
    ui::theme::restyle,
};

pub(super) fn page(view: WeakEntity<Fleetop>) -> SettingPage {
    let theme = choice(
        view.clone(),
        "theme",
        &[
            (Appearance::Light, Some(IconName::Sun), "Light"),
            (Appearance::Dark, Some(IconName::Moon), "Dark"),
            (Appearance::System, Some(IconName::Monitor), "System"),
        ],
        |app| app.layout.theme,
        |app, theme, window, cx| {
            app.edit_preferences(|layout| layout.theme = theme, cx);
            restyle(&app.layout, window, cx);
        },
    );
    let size = choice(
        view,
        "scale",
        &[
            (Scale::Normal, None, "Normal"),
            (Scale::Large, None, "Large"),
        ],
        |app| app.layout.scale,
        |app, scale, window, cx| {
            app.edit_preferences(|layout| layout.scale = scale, cx);
            restyle(&app.layout, window, cx);
        },
    );
    SettingPage::new("Appearance")
        .icon(IconName::Palette)
        .resettable(false)
        .group(
            SettingGroup::new()
                .item(
                    SettingItem::new("Theme", theme)
                        .description("System follows the desktop light or dark mode."),
                )
                .item(
                    SettingItem::new("Size", size)
                        .description("Large enlarges text, spacing and controls."),
                ),
        )
}
