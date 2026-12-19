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
        setting::{SettingField, Settings},
    },
    prelude::*,
    *,
};

use super::{Colors, dp, palette, row};
use crate::app::Fleetop;

/// The open settings page and the editor it keeps across renders.
pub(crate) struct SettingsPanel {
    focus: FocusHandle,
    picker: appearance::Picker,
    preview: Option<(crate::settings::AlertSound, Task<()>)>,
    template: Entity<InputState>,
    _template_events: Subscription,
    recorder: FocusHandle,
    pub(crate) recording: bool,
    record_error: Option<&'static str>,
    _recorder_blur: Subscription,
}

impl Fleetop {
    pub(crate) fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_picker(false, window, cx);
        if let Some(panel) = self.settings.take() {
            let template = panel.template.read(cx).value();
            self.save_template(&template, cx);
            if panel.recording {
                self.sync_hotkey();
            }
            // Esc only reaches the app through a focused element.
            if let Some(detail) = &self.detail {
                window.focus(&detail.focus, cx);
            }
        } else {
            self.updates.update(cx, |updates, cx| updates.refresh(cx));
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            let template = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(terminal::EXAMPLE)
                    .default_value(self.layout.terminal.template.clone())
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
            let blur = Self::recorder_blur(&recorder, window, cx);
            self.settings = Some(SettingsPanel {
                focus,
                picker: appearance::Picker::default(),
                preview: None,
                template,
                _template_events: events,
                recorder,
                recording: false,
                record_error: None,
                _recorder_blur: blur,
            });
        }
        cx.notify();
    }

    fn recorder_blur(
        recorder: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.on_blur(recorder, window, |app, _, cx| app.stop_recording(cx))
    }

    /// Blur listeners belong to a window, and hiding to the tray replaces it.
    pub(crate) fn watch_recorder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(panel) = &mut self.settings {
            panel._recorder_blur = Self::recorder_blur(&panel.recorder, window, cx);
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
                            .searchable(false)
                            .page(general::page(
                                view.clone(),
                                panel.recorder.clone(),
                                self.layout.close == crate::settings::CloseAction::Hide,
                            ))
                            .page(appearance::page(view.clone()))
                            .page(terminal::page(
                                view.clone(),
                                panel.template.clone(),
                                self.layout.terminal.custom,
                            ))
                            .page(alerts::page(view))
                            .page(about::page(self.updates.clone())),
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
