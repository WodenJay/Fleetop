use super::choice;
use crate::{app::Fleetop, settings::CloseAction};
use gpui_kit::{
    WeakEntity,
    assets::IconName,
    component::setting::{SettingGroup, SettingItem, SettingPage},
};

pub(super) fn page(view: WeakEntity<Fleetop>) -> SettingPage {
    let close = choice(
        view,
        "close",
        &[
            (CloseAction::Hide, None, "Hide to tray"),
            (CloseAction::Quit, None, "Quit"),
        ],
        |app| app.layout.close,
        |app, close, _, cx| app.edit_preferences(|layout| layout.close = close, cx),
    );
    SettingPage::new("General")
        .icon(IconName::SlidersHorizontal)
        .resettable(false)
        .group(SettingGroup::new().item(SettingItem::new("When closing the window", close)))
}
