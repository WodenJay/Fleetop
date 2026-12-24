use super::choice;
use crate::{
    app::Fleetop,
    settings::{CloseAction, ShortcutMode},
    ui::{dp, palette, row},
};
use gpui_kit::{
    assets::IconName,
    component::{
        Disableable, Sizable,
        button::{Button, ButtonVariants},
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
    hiding: bool,
    shortcut: Option<&str>,
) -> SettingPage {
    let switch = view.clone();
    let checked = panel.autostart;
    let autostart = SettingField::switch(
        move |_| checked,
        move |on, cx| {
            let _ = switch.update(cx, |app, cx| {
                if let Some(panel) = &mut app.settings
                    && app.layout.close == CloseAction::Hide
                {
                    crate::autostart::apply(on);
                    panel.autostart = crate::autostart::preference(&app.layout);
                    cx.notify();
                }
            });
        },
    );
    let close = choice(
        view.clone(),
        "close",
        &[
            (CloseAction::Hide, None, "Hide to tray"),
            (CloseAction::Quit, None, "Quit"),
        ],
        |app| app.layout.close,
        |app, close, _, cx| {
            app.edit_preferences(|layout| crate::autostart::change_close(layout, close), cx);
            if let Some(panel) = &mut app.settings {
                panel.autostart = crate::autostart::preference(&app.layout);
            }
        },
    );
    SettingPage::new("General")
        .icon(IconName::SlidersHorizontal)
        .resettable(false)
        .group(
            SettingGroup::new()
                .item(
                    SettingItem::new("Start automatically", autostart)
                        .description("Start in the background when you sign in. Works only with Hide to tray.")
                        .disabled(!hiding),
                )
                .item(SettingItem::new("When closing the window", close))
                .item(
                    SettingItem::new(
                        "Show or hide Fleetop",
                        hotkey(view.clone(), panel.recorder.clone(), hiding),
                    )
                    .description("A global shortcut. Works only with Hide to tray.")
                    .disabled(!hiding),
                )
                .item(
                    SettingItem::new("Shortcut mode", shortcut_mode(view))
                        .description(crate::hotkey::peek_hint(shortcut))
                        .disabled(!hiding),
                ),
        )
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

fn hotkey(
    view: WeakEntity<Fleetop>,
    recorder: FocusHandle,
    enabled: bool,
) -> SettingField<SharedString> {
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
                                .disabled(!enabled)
                                .on_click(on(Fleetop::start_recording)),
                        ),
                    )
                    .child(
                        Button::new("hotkey-clear")
                            .ghost()
                            .small()
                            .label("Clear")
                            .disabled(!enabled || saved.is_none())
                            .on_click(on(|app, _, cx| app.save_hotkey(None, cx))),
                    )
                    .child(
                        Button::new("hotkey-reset")
                            .ghost()
                            .small()
                            .label("Reset")
                            .disabled(!enabled || saved.as_deref() == Some(crate::hotkey::DEFAULT))
                            .on_click(on(|app, _, cx| {
                                app.save_hotkey(Some(crate::hotkey::DEFAULT.into()), cx)
                            })),
                    ),
            )
            .children(error.filter(|_| enabled).map(|error| {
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
