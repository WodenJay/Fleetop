use super::*;
use fleetop_core::sounds::{self, AlertSound};
use gpui_kit::component::setting::{SettingGroup, SettingItem, SettingPage};
use std::time::Duration;

pub(super) fn page(view: WeakEntity<Fleetop>) -> SettingPage {
    let field =
        SettingField::render(move |_, _, cx| {
            let Some(app) = view.upgrade() else {
                return div();
            };
            segmented(
                "alert-sound",
                &[
                    (AlertSound::Chime, None, "Chime"),
                    (AlertSound::Marimba, None, "Marimba"),
                    (AlertSound::Glass, None, "Glass"),
                ],
                app.read(cx).layout.alert_sound,
                palette(cx),
                |button, value| {
                    let hover = view.clone();
                    let click = view.clone();
                    button
                        .on_hover(move |inside, _, cx| {
                            let _ = hover.update(cx, |app, cx| {
                    let Some(panel) = &mut app.settings else { return };
                    if crate::UI_SMOKE.get().is_some() { return; }
                    if *inside {
                        sounds::stop_preview();
                        panel.preview = Some((value, cx.spawn(async move |_, cx| {
                            cx.background_executor().timer(Duration::from_millis(150)).await;
                            sounds::play(value);
                        })));
                    } else if matches!(panel.preview, Some((sound, _)) if sound == value) {
                        panel.preview = None;
                    }
                });
                        })
                        .on_click(move |_, _, cx| {
                            let _ = click.update(cx, |app, cx| {
                                app.edit_preferences(|layout| layout.alert_sound = value, cx)
                            });
                        })
                },
            )
        });
    SettingPage::new("Alerts")
        .icon(IconName::Bell)
        .resettable(false)
        .group(
            SettingGroup::new().item(
                SettingItem::new("Availability alert sound", field)
                    .layout(Axis::Vertical)
                    .description("Hover to preview. Click to select."),
            ),
        )
}
