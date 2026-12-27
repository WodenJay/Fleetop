use crate::{
    app::Fleetop,
    settings::ShortcutMode,
    ui::{dp, palette, row},
};
use fleetop_core::daemon::{Client, Monitoring};
use gpui_kit::{
    assets::IconName,
    component::{
        Disableable, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        notification::Notification,
        setting::{SettingField, SettingGroup, SettingItem, SettingPage},
    },
    prelude::*,
    *,
};

const TOGGLE: &str = "toggle";
const HOLD: &str = "hold";

pub(super) fn page(
    view: WeakEntity<Fleetop>,
    panel: &super::SettingsPanel,
    shortcut: Option<&str>,
    monitoring: Monitoring,
) -> SettingPage {
    let switch = view.clone();
    let checked = panel.autostart;
    let autostart = SettingField::switch(
        move |_| checked,
        move |on, cx| {
            let _ = switch.update(cx, |app, cx| {
                if let Some(panel) = &mut app.settings {
                    panel.autostart = super::autostart(Some(on));
                    cx.notify();
                }
            });
        },
    );
    let shown = view.clone();
    let switch = view.clone();
    let lazy_stream = SettingField::switch(
        move |cx| {
            shown
                .upgrade()
                .is_some_and(|app| app.read(cx).layout.shared.lazy_stream())
        },
        move |on, cx| {
            let _ = switch.update(cx, |app, cx| {
                app.edit_preferences(|layout| layout.shared.lazy_stream = Some(on), cx)
            });
        },
    );
    SettingPage::new("General")
        .icon(IconName::SlidersHorizontal)
        .resettable(false)
        .group(
            SettingGroup::new()
                .item(
                    SettingItem::new("Start automatically", autostart)
                        .description("Start monitoring in the background when you sign in."),
                )
                .item(
                    SettingItem::new("Lazy stream", lazy_stream)
                        .description("Save bandwidth when the desktop app and CLI are closed. Monitoring and alerts stay active."),
                )
                .item(
                    SettingItem::new("Network usage", usage_field(view.clone()))
                        .description("Total monitoring traffic since last reset."),
                )
                .item(
                    SettingItem::new(
                        "Show or hide Fleetop",
                        hotkey(view.clone(), panel.recorder.clone()),
                    )
                    .description("Monitoring and this global shortcut stay active when you close the window."),
                )
                .item(
                    SettingItem::new("Shortcut mode", shortcut_mode(view.clone()))
                        .description(crate::hotkey::peek_hint(shortcut)),
                )
                .item(monitor_switch(view.clone(), monitoring, Monitoring::GpuOnly,
                    "CPU Monitoring", "Track CPU usage, load and processes."))
                .item(monitor_switch(view, monitoring, Monitoring::CpuOnly,
                    "GPU Monitoring", "Track GPUs, NPUs and TPUs. Turning this off pauses availability alerts.")),
        )
}

fn usage_field(view: WeakEntity<Fleetop>) -> SettingField<SharedString> {
    SettingField::render(move |_, _, cx| {
        let usage = view
            .upgrade()
            .and_then(|app| app.read(cx).sessions.network_usage);
        row()
            .gap(dp(8.))
            .child(usage.map_or_else(|| "—".into(), |total| total.to_string()))
            .child(
                Button::new("reset-network-usage")
                    .small()
                    .ghost()
                    .label("Reset")
                    .disabled(usage.is_none_or(|total| total.bytes == 0))
                    .on_click(confirm_reset),
            )
    })
}

fn confirm_reset(_: &ClickEvent, window: &mut Window, cx: &mut App) {
    window.open_alert_dialog(cx, |dialog, _, _| {
        dialog
            .title("Reset network usage?")
            .description("Clear the total for all hosts and start counting again.")
            .show_cancel(true)
            .ok_text("Reset")
            .on_ok(|_, window, cx| {
                let result = Client::connect()
                    .and_then(|client| client.ok_or(std::io::ErrorKind::NotConnected.into()))
                    .and_then(|mut client| client.reset_network_usage());
                if let Err(error) = result {
                    eprintln!("Cannot reset network usage: {error}");
                    window.push_notification(
                        Notification::error("Could not reset network usage. Try again."),
                        cx,
                    );
                }
                true
            })
    });
}

fn monitor_switch(
    view: WeakEntity<Fleetop>,
    current: Monitoring,
    when_off: Monitoring,
    label: &'static str,
    description: &'static str,
) -> SettingItem {
    let checked = current != when_off;
    let locked = checked && current != Monitoring::Both;
    let field = SettingField::switch(
        move |_| checked,
        move |on, cx| {
            let _ = view.update(cx, |app, cx| {
                let next = if on { Monitoring::Both } else { when_off };
                app.edit_preferences(|layout| layout.shared.monitoring = Some(next), cx);
            });
        },
    );
    SettingItem::new(label, field)
        .disabled(locked)
        .description(if locked {
            "Keep at least one type of monitoring on."
        } else {
            description
        })
}

fn shortcut_mode(view: WeakEntity<Fleetop>) -> SettingField<SharedString> {
    let shown = view.clone();
    SettingField::dropdown(
        vec![
            (TOGGLE.into(), "Toggle".into()),
            (HOLD.into(), "Hold to peek".into()),
        ],
        move |cx| {
            let mode = shown
                .upgrade()
                .map(|app| app.read(cx).layout.shortcut_mode)
                .unwrap_or_default();
            match mode {
                ShortcutMode::Toggle => TOGGLE.into(),
                ShortcutMode::Hold => HOLD.into(),
            }
        },
        move |value, cx| {
            let mode = if value == HOLD {
                ShortcutMode::Hold
            } else {
                ShortcutMode::Toggle
            };
            let _ = view.update(cx, |app, cx| {
                app.edit_preferences(|layout| layout.shortcut_mode = mode, cx)
            });
        },
    )
}

fn hotkey(view: WeakEntity<Fleetop>, recorder: FocusHandle) -> SettingField<SharedString> {
    SettingField::render(move |_, _, cx| {
        let Some(app) = view.upgrade() else {
            return div();
        };
        let app = app.read(cx);
        let Some(panel) = &app.settings else {
            return div();
        };
        let saved = (*app.layout.window_hotkey).clone();
        let label: SharedString = match (panel.recording, &saved) {
            (true, _) => "Press keys…".into(),
            (false, Some(text)) => text.clone().into(),
            (false, None) => "Off".into(),
        };
        let error = panel
            .record_error
            .map(String::from)
            .or_else(|| app.hotkey.error.clone());
        let p = palette(cx);
        let on = |handler: fn(&mut Fleetop, &mut Window, &mut Context<Fleetop>)| {
            let view = view.clone();
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                let _ = view.update(cx, |app, cx| handler(app, window, cx));
            }
        };
        let keys = {
            let view = view.clone();
            move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
                let _ = view.update(cx, |app, cx| app.record_hotkey(event, window, cx));
            }
        };
        div()
            .flex()
            .flex_col()
            .items_end()
            .gap(dp(6.))
            .child(
                row()
                    .gap(dp(8.))
                    .child(
                        div().track_focus(&recorder).on_key_down(keys).child(
                            Button::new("hotkey")
                                .outline()
                                .small()
                                .label(label)
                                .when(panel.recording, |button| button.bg(rgb(p.highlight)))
                                .on_click(on(Fleetop::start_recording)),
                        ),
                    )
                    .child(
                        Button::new("hotkey-clear")
                            .ghost()
                            .small()
                            .label("Clear")
                            .disabled(saved.is_none())
                            .on_click(on(|app, _, cx| app.save_hotkey(None, cx))),
                    )
                    .child(
                        Button::new("hotkey-reset")
                            .ghost()
                            .small()
                            .label("Reset")
                            .disabled(saved.as_deref() == Some(crate::hotkey::DEFAULT))
                            .on_click(on(|app, _, cx| {
                                app.save_hotkey(Some(crate::hotkey::DEFAULT.into()), cx)
                            })),
                    ),
            )
            .children(error.map(|error| {
                div()
                    .text_size(dp(12.))
                    .text_color(rgb(p.error))
                    .child(error)
            }))
    })
}

impl Fleetop {
    fn start_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.settings else {
            return;
        };
        panel.recording = true;
        panel.record_error = None;
        window.focus(&panel.recorder, cx);
        self.sync_hotkey();
        cx.notify();
    }

    pub(super) fn stop_recording(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = &mut self.settings
            && panel.recording
        {
            panel.recording = false;
            panel.record_error = None;
            self.sync_hotkey();
            cx.notify();
        }
    }

    fn save_hotkey(&mut self, hotkey: Option<String>, cx: &mut Context<Self>) {
        // Syncing once avoids re-registering the old combo first.
        if let Some(panel) = &mut self.settings {
            panel.recording = false;
            panel.record_error = None;
        }
        self.edit_preferences(|layout| *layout.window_hotkey = hotkey, cx);
    }

    fn record_hotkey(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.settings else {
            return;
        };
        if !panel.recording {
            return;
        }
        cx.stop_propagation();
        // Settings focus keeps Esc working to close the page.
        if event.keystroke.key == "escape" {
            window.focus(&panel.focus, cx);
            return self.stop_recording(cx);
        }
        match crate::hotkey::record(&event.keystroke) {
            Ok(None) => {}
            Ok(Some(text)) => {
                window.focus(&panel.focus, cx);
                self.save_hotkey(Some(text), cx);
            }
            Err(error) => {
                panel.record_error = Some(error);
                cx.notify();
            }
        }
    }
}
