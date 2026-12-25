mod about;
mod alerts;
mod appearance;
mod general;
mod terminal;

use gpui_kit::{
    assets::IconName,
    component::{
        Icon, Sizable,
        button::{Button, ButtonVariants},
        input::{InputEvent, InputState},
        setting::{SelectIndex, SettingField, Settings, SettingsState},
    },
    prelude::*,
    *,
};

use super::{Colors, dp, palette, row, theme};
use crate::app::Fleetop;

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct SettingsDraft {
    pub page: usize,
    pub group: Option<usize>,
    pub template: String,
}

/// The open settings page and the editor it keeps across renders.
pub(crate) struct SettingsPanel {
    state: Entity<SettingsState>,
    focus: FocusHandle,
    picker: appearance::Picker,
    preview: Option<(crate::settings::AlertSound, Task<()>)>,
    template: Entity<InputState>,
    _template_events: Subscription,
    autostart: bool,
    _activation: Subscription,
    recorder: FocusHandle,
    recording: bool,
    record_error: Option<&'static str>,
    _recorder_blur: Subscription,
}

fn autostart(change: Option<bool>) -> bool {
    fleetop_core::daemon::Client::connect()
        .and_then(|client| client.ok_or(std::io::ErrorKind::NotConnected.into()))
        .and_then(|mut client| client.autostart(change))
        .unwrap_or_else(|e| {
            eprintln!("Cannot access automatic startup: {e}");
            false
        })
}

impl SettingsPanel {
    pub(super) fn draft(&self, cx: &App) -> SettingsDraft {
        let index = self.state.read(cx).selected_index();
        SettingsDraft {
            page: index.page_ix,
            group: index.group_ix,
            template: self.template.read(cx).value().to_string(),
        }
    }

    /// Focus and blur listeners belong to `window`, so another window needs a new panel.
    pub(crate) fn open(
        app: &Fleetop,
        draft: Option<SettingsDraft>,
        window: &mut Window,
        cx: &mut Context<Fleetop>,
    ) -> Self {
        let state = cx.new(|cx| SettingsState::new(window, cx));
        let text = if let Some(draft) = draft {
            state.update(cx, |state, cx| {
                state.set_selected_index(
                    SelectIndex {
                        page_ix: draft.page,
                        group_ix: draft.group,
                    },
                    cx,
                )
            });
            draft.template
        } else {
            app.layout.terminal.template.clone()
        };
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let template = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(terminal::EXAMPLE)
                .default_value(text)
        });
        let events = cx.subscribe(&template, |app, input, event: &InputEvent, cx| {
            match event {
                InputEvent::Blur | InputEvent::PressEnter { .. } => {
                    let template = input.read(cx).value();
                    app.save_template(&template, cx);
                }
                // Validation follows the text as it is typed.
                InputEvent::Change => cx.notify(),
                InputEvent::Focus => {}
            }
        });
        let recorder = cx.focus_handle();
        let blur = cx.on_blur(&recorder, window, |app, _, cx| app.stop_recording(cx));
        Self {
            state,
            focus,
            picker: appearance::Picker::default(),
            preview: None,
            template,
            _template_events: events,
            autostart: autostart(None),
            _activation: cx.observe_window_activation(window, |app, window, cx| {
                if window.is_window_active()
                    && let Some(panel) = &mut app.settings
                {
                    panel.autostart = autostart(None);
                    cx.notify();
                }
            }),
            recorder,
            recording: false,
            record_error: None,
            _recorder_blur: blur,
        }
    }

    /// Whether the next keys become the shortcut instead of doing anything else.
    pub(crate) fn recording(&self) -> bool {
        self.recording
    }
}

impl Fleetop {
    pub(crate) fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.is_some() {
            self.close_picker(false, window, cx);
            self.finish_settings(cx);
            self.settings = None;
            // Esc only reaches the app through a focused element.
            if let Some(detail) = self.overlays.detail() {
                window.focus(&detail.focus, cx);
            }
        } else {
            self.updates.update(cx, |updates, cx| updates.refresh(cx));
            self.settings = Some(SettingsPanel::open(self, None, window, cx));
        }
        cx.notify();
    }

    /// Ends what losing the focus would end.
    fn finish_settings(&mut self, cx: &mut Context<Self>) {
        self.stop_recording(cx);
        if let Some(panel) = &self.settings {
            let template = panel.template.read(cx).value();
            self.save_template(&template, cx);
        }
    }

    /// The window is about to hide or close, which drops focus without a blur.
    pub(crate) fn suspend_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_settings(cx);
        if let Some(panel) = &mut self.settings {
            panel.picker.close(false);
        }
        // Ends a preview at once: a hidden window draws no frames to fade it out.
        theme::restyle(&self.layout, window, cx);
    }

    /// A new window replaced the one that the panel was opened in.
    pub(crate) fn reopen_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(panel) = &self.settings {
            self.settings = Some(SettingsPanel::open(self, Some(panel.draft(cx)), window, cx));
        }
    }

    fn save_template(&mut self, template: &str, cx: &mut Context<Self>) {
        if self.layout.terminal.template != template {
            self.edit_preferences(|layout| layout.terminal.template = template.into(), cx);
        }
    }

    pub(super) fn settings_layer(&self, cx: &Context<Self>) -> Option<Div> {
        let panel = self.settings.as_ref()?;
        let p = palette(cx);
        let view = cx.weak_entity();
        let back = super::back_link("close-settings", "Back", p)
            .on_click(cx.listener(|app, _, window, cx| app.toggle_settings(window, cx)));
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .track_focus(&panel.focus)
                .flex()
                .flex_col()
                .bg(rgb(p.bg))
                .child(row().flex_shrink_0().px(dp(16.)).py(dp(8.)).child(back))
                .child(
                    div().flex_1().min_h_0().child(
                        Settings::new("settings")
                            .state(&panel.state)
                            .searchable(false)
                            .page(general::page(
                                view.clone(),
                                panel,
                                self.layout.window_hotkey.as_deref(),
                            ))
                            .page(appearance::page(view.clone()))
                            .page(terminal::page(
                                view.clone(),
                                panel.template.clone(),
                                self.layout.terminal.custom,
                            ))
                            .page(alerts::page(view.clone()))
                            .page(about::page(view, self.updates.clone())),
                    ),
                ),
        )
    }
}

fn segmented<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &[(T, Option<IconName>, &'static str)],
    current: T,
    p: Colors,
    configure: impl Fn(Button, T) -> Button,
) -> Div {
    row()
        .rounded(dp(8.))
        .bg(rgb(p.panel))
        .border_1()
        .border_color(rgb(p.line))
        .children(
            options
                .iter()
                .enumerate()
                .map(|(i, &(value, icon, label))| {
                    let button = Button::new((id, i))
                        .ghost()
                        .small()
                        .when_some(icon, |button, icon| button.icon(Icon::new(icon)))
                        .label(label)
                        .when(value == current, |button| button.bg(rgb(p.highlight)));
                    configure(button, value)
                }),
        )
}

/// A segmented field that shows one app setting and applies the picked value.
fn choice<T: Copy + PartialEq + 'static>(
    view: WeakEntity<Fleetop>,
    id: &'static str,
    options: &'static [(T, Option<IconName>, &'static str)],
    get: fn(&Fleetop) -> T,
    set: fn(&mut Fleetop, T, &mut Window, &mut Context<Fleetop>),
) -> SettingField<SharedString> {
    SettingField::render(move |_, _, cx| {
        let Some(app) = view.upgrade() else {
            return div();
        };
        let view = view.clone();
        segmented(
            id,
            options,
            get(app.read(cx)),
            palette(cx),
            |button, value| {
                let view = view.clone();
                button.on_click(move |_, window, cx| {
                    let _ = view.update(cx, |app, cx| set(app, value, window, cx));
                })
            },
        )
    })
}
