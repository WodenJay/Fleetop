use super::*;
use fleetop_core::{
    daemon::{AlertState, AlertTarget},
    sounds::{self, AlertSound},
};
use gpui_kit::component::{
    WindowExt,
    menu::{DropdownMenu, PopupMenuItem},
    notification::Notification,
    setting::{SettingGroup, SettingItem, SettingPage},
};
use std::time::Duration;

pub(super) fn page(view: WeakEntity<Fleetop>) -> SettingPage {
    let records = view.clone();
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
                SettingItem::new("Availability alerts", list(records)).layout(Axis::Vertical),
            ),
        )
        .group(
            SettingGroup::new().item(
                SettingItem::new("Availability alert sound", field)
                    .layout(Axis::Vertical)
                    .description("Hover to preview. Click to select."),
            ),
        )
}

fn list(view: WeakEntity<Fleetop>) -> SettingField<SharedString> {
    SettingField::render(move |_, _, cx| {
        let Some(app) = view.upgrade() else {
            return div();
        };
        let alerts = &app.read(cx).sessions.alerts;
        let enabled = app.read(cx).layout.shared.monitoring().gpu();
        let owner = view.clone();
        let create = Button::new("dynamic-alert")
            .small()
            .label("Watch group or all visible hosts…")
            .dropdown_menu(move |mut menu, _, cx| {
                let Some(app) = owner.upgrade() else {
                    return menu;
                };
                let groups = app
                    .read(cx)
                    .layout
                    .groups()
                    .map(|name| AlertTarget::Group(name.to_owned()));
                menu = menu.scrollable(true);
                for target in std::iter::once(AlertTarget::AllVisible).chain(groups) {
                    let view = owner.clone();
                    menu = menu.item(PopupMenuItem::new(target.label()).on_click(
                        move |_, window, cx| {
                            let _ = view.update(cx, |app, cx| {
                                crate::ui::organize::custom_alert(app, target.clone(), window, cx)
                            });
                        },
                    ));
                }
                menu
            });
        let p = palette(cx);
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(dp(8.))
            .when(!enabled, |list| {
                list.child("Turn on GPU Monitoring in General to use availability alerts.")
            })
            .when(enabled && alerts.is_empty(), |list| {
                list.child("No alerts.")
            })
            .children(alerts.iter().rev().map(|alert| {
                let id = alert.id.clone();
                let (state, action) = match alert.state(enabled) {
                    AlertState::Triggered => ("Triggered", "Delete"),
                    AlertState::Paused => ("Paused", "Cancel"),
                    AlertState::Waiting => ("Waiting", "Cancel"),
                };
                let remove = Button::new(SharedString::from(format!("remove-alert-{id}")))
                    .small()
                    .label(action)
                    .on_click(move |_, window, cx| {
                        if let Err(error) = fleetop_core::daemon::Client::remove_alert(&id) {
                            window.push_notification(Notification::error(error.to_string()), cx);
                        }
                    });
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap(dp(4.))
                    .p(dp(10.))
                    .rounded(dp(8.))
                    .bg(rgb(p.panel))
                    .child(
                        row()
                            .justify_between()
                            .child(format!("{state} · {}", alert.targets.label()))
                            .child(remove),
                    )
                    .child(alert.condition.label())
                    .children(alert.triggered.iter().map(|trigger| {
                        div().child(format!(
                            "{} · {} · {}",
                            trigger.at,
                            trigger.alias,
                            trigger.device_labels()
                        ))
                    }))
                    .child(div().text_size(dp(12.)).child(format!("ID {}", alert.id)))
            }))
            .when(enabled, |list| list.child(row().child(create)))
    })
}
