use gpui_kit::{
    assets::IconName,
    component::{
        input::{Input, InputState},
        setting::{SettingField, SettingGroup, SettingItem, SettingPage},
    },
    prelude::*,
    *,
};

use super::choice;
use crate::{
    app::Fleetop,
    ssh::terminal::{AUTO, check},
    ui::{dp, palette},
};

pub(super) const EXAMPLE: &str = if cfg!(windows) {
    "wt.exe {ssh}"
} else {
    "alacritty -e {ssh}"
};

pub(super) fn page(
    view: WeakEntity<Fleetop>,
    template: Entity<InputState>,
    custom: bool,
) -> SettingPage {
    let mode = choice(
        view,
        "terminal",
        &[(false, None, "Auto"), (true, None, "Custom")],
        |app| app.layout.terminal.custom,
        |app, custom, _, cx| app.edit_preferences(|layout| layout.terminal.custom = custom, cx),
    );
    let editor = SettingField::render(move |_, _, cx| {
        let error = check(&template.read(cx).value()).err();
        div()
            .flex()
            .flex_col()
            .gap(dp(6.))
            .w_full()
            .max_w(dp(560.))
            .child(Input::new(&template))
            .children(error.map(|error| {
                div()
                    .text_size(dp(12.))
                    .text_color(rgb(palette(cx).error))
                    .child(format!("{error}. Using Auto for now."))
            }))
    });
    let mut group = SettingGroup::new().item(SettingItem::new("Open with", mode).description(AUTO));
    if custom {
        group = group.item(
            SettingItem::new("Command", editor)
                .layout(Axis::Vertical)
                .description(format!(
                    "Put {{ssh}} where the SSH command goes. Quote paths with spaces. Example: {EXAMPLE}"
                )),
        );
    }
    SettingPage::new("Terminal")
        .icon(IconName::Terminal)
        .resettable(false)
        .group(group)
}
