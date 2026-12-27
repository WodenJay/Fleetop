use super::settings::SettingsPanel;
use crate::{app::Fleetop, settings::Mode};
use fleetop_core::daemon::Monitoring;
use gpui_kit::{
    Context, Focusable, KeyDownEvent, Keystroke, Modifiers, Subscription, Window,
    component::WindowExt,
};

#[derive(Debug, PartialEq, Eq)]
enum Shortcut {
    Pass,
    CancelNote,
    ClearSearch,
    ClearSelection,
    SelectAll,
    FocusSearch,
    ToggleMode,
    ToggleResource,
    ToggleSettings,
    CloseStats,
    Capture(ViewKey),
}

#[derive(Debug, PartialEq, Eq)]
enum ViewKey {
    StepPicker(isize),
    ClosePicker(bool),
    CancelDrag,
    CloseSettings,
    CloseDetail,
}

#[derive(Default)]
struct KeyState {
    monitoring: Monitoring,
    dialog: bool,
    recording: bool,
    note: bool,
    picker: bool,
    settings: bool,
    detail: bool,
    dragging: bool,
    tile: bool,
    selected: bool,
    filtered: bool,
    search_focused: bool,
    input_focused: bool,
}

impl KeyState {
    fn resolve(&self, stroke: &Keystroke) -> Shortcut {
        use Shortcut::*;
        use ViewKey::*;
        let key = stroke.key.as_str();
        if self.dialog || self.recording {
            return Pass;
        }
        if self.note {
            return if key == "escape" { CancelNote } else { Pass };
        }
        let primary = stroke.modifiers == Modifiers::control()
            || (cfg!(target_os = "macos") && stroke.modifiers == Modifiers::command());
        let editing = self.search_focused || self.input_focused;
        // Tile retains the filter but has no search field to clear.
        let clear_search = !self.tile
            && !self.settings
            && (self.search_focused || (self.filtered && !self.detail));
        match key {
            "up" if self.picker => Capture(StepPicker(-1)),
            "down" if self.picker => Capture(StepPicker(1)),
            "enter" | "escape" if self.picker => Capture(ClosePicker(key == "enter")),
            "escape" if clear_search => ClearSearch,
            "escape" if self.dragging => Capture(CancelDrag),
            "escape" if self.settings => Capture(CloseSettings),
            "escape" if self.detail => Capture(CloseDetail),
            "escape" if self.selected => ClearSelection,
            "a" if primary && !editing && !self.settings && !self.detail => SelectAll,
            _ if self.tile => Pass,
            "," if primary => ToggleSettings,
            _ if self.settings => Pass,
            "o" if primary => ToggleMode,
            "r" if self.monitoring == Monitoring::Both
                && stroke.modifiers == Modifiers::none()
                && !editing
                && !self.dragging =>
            {
                ToggleResource
            }
            "k" if primary && !editing => FocusSearch,
            "/" if stroke.modifiers == Modifiers::none() && !editing => FocusSearch,
            _ => Pass,
        }
    }
}

impl Fleetop {
    fn shortcut(
        &self,
        stroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Shortcut {
        if self.stats.open && self.settings.is_none() && !window.has_active_dialog(cx) {
            return match stroke.key.as_str() {
                "escape" => Shortcut::CloseStats,
                "," if stroke.modifiers.control || stroke.modifiers.platform => {
                    Shortcut::ToggleSettings
                }
                _ => Shortcut::Pass,
            };
        }
        KeyState {
            monitoring: self.layout.shared.monitoring(),
            dialog: window.has_active_dialog(cx),
            recording: self.settings.as_ref().is_some_and(SettingsPanel::recording),
            note: self.overlays.editing() || self.layout.pending_note.is_some(),
            picker: self.picker_open(),
            settings: self.settings.is_some(),
            detail: self.overlays.detail().is_some(),
            dragging: self.motion.reorder.dragging(),
            tile: self.layout.tile,
            selected: !self.selection.is_empty(),
            filtered: self.search.read(cx).text().len() > 0,
            search_focused: self.search.focus_handle(cx).is_focused(window),
            input_focused: matches!(stroke.key.as_str(), "a" | "k" | "/" | "r")
                && window.has_focused_input(cx),
        }
        .resolve(stroke)
    }

    // After a menu or detail closes there may be no focus path to the dashboard.
    pub(crate) fn intercept_shortcuts(cx: &mut Context<Self>) -> Subscription {
        let view = cx.weak_entity();
        cx.intercept_keystrokes(move |event, window, cx| {
            let stroke = &event.keystroke;
            if stroke.modifiers == Modifiers::none()
                && !matches!(stroke.key.as_str(), "escape" | "/" | "r")
            {
                return;
            }
            let Some(app) = view.upgrade() else { return };
            if app.read(cx).layout.incompatible.is_some() || !app.read(cx).main.is(window) {
                return;
            }
            app.update(cx, |app, cx| {
                match app.shortcut(stroke, window, cx) {
                    Shortcut::Pass | Shortcut::Capture(_) => return,
                    Shortcut::CancelNote => {
                        app.overlays.take_editor();
                        app.layout.discard_draft();
                        cx.notify();
                    }
                    Shortcut::ClearSelection => {
                        app.selection.clear();
                        cx.notify();
                        // Menus still need this Esc to dismiss themselves.
                        return;
                    }
                    Shortcut::ClearSearch => {
                        app.search
                            .update(cx, |state, cx| state.set_value("", window, cx));
                        window.blur(cx);
                    }
                    Shortcut::SelectAll => app.select_all(cx),
                    Shortcut::FocusSearch => app.focus_search(window, cx),
                    Shortcut::CloseStats => app.toggle_stats(cx),
                    Shortcut::ToggleSettings => app.toggle_settings(window, cx),
                    Shortcut::ToggleResource => app.set_cpu_view(!app.layout.cpu_view, cx),
                    Shortcut::ToggleMode => {
                        let mode = match app.layout.mode {
                            Mode::Cards => Mode::Overview,
                            Mode::Overview => Mode::Cards,
                        };
                        app.set_mode(mode, window, cx);
                    }
                }
                window.prevent_default();
                cx.stop_propagation();
            });
        })
    }

    pub(super) fn capture_shortcut(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // GPUI can still run capture after interception. Don't dismiss a second layer.
        if window.default_prevented() {
            return;
        }
        if event.keystroke.key == "escape" {
            // A press below the drag threshold must not turn into a drag after Esc.
            self.motion.reorder.cancel_pending_press();
        } else if !self.picker_open() {
            return;
        }
        let Shortcut::Capture(key) = self.shortcut(&event.keystroke, window, cx) else {
            return;
        };
        match key {
            ViewKey::StepPicker(delta) => self.step_picker(delta, window, cx),
            ViewKey::ClosePicker(confirm) => self.close_picker(confirm, window, cx),
            ViewKey::CancelDrag => {
                self.finish_drag(false, cx);
            }
            ViewKey::CloseSettings => self.toggle_settings(window, cx),
            ViewKey::CloseDetail => self.close_detail(cx),
        }
        cx.stop_propagation();
    }
}

#[cfg(test)]
mod tests {
    use super::{KeyState, Keystroke, Monitoring, Shortcut::*, ViewKey::*};

    fn key(key: &'static str) -> Keystroke {
        Keystroke::parse(key).unwrap()
    }

    #[test]
    fn resource_switch_keeps_working_in_detail_but_never_steals_typing() {
        let mut state = KeyState {
            detail: true,
            ..Default::default()
        };
        assert_eq!(state.resolve(&key("r")), ToggleResource);
        state.monitoring = Monitoring::CpuOnly;
        assert_eq!(state.resolve(&key("r")), Pass);
        state.monitoring = Monitoring::Both;
        state.input_focused = true;
        assert_eq!(state.resolve(&key("r")), Pass);
        state.input_focused = false;
        state.search_focused = true;
        assert_eq!(state.resolve(&key("r")), Pass);
    }

    #[test]
    fn escape_clears_search_before_selection_except_in_tile() {
        let esc = key("escape");
        let mut state = KeyState {
            selected: true,
            filtered: true,
            ..Default::default()
        };
        assert_eq!(state.resolve(&esc), ClearSearch);
        state.tile = true;
        assert_eq!(state.resolve(&esc), ClearSelection);
        state.tile = false;
        state.filtered = false;
        state.search_focused = true;
        assert_eq!(state.resolve(&esc), ClearSearch);
        state.search_focused = false;
        assert_eq!(state.resolve(&esc), ClearSelection);
        state.selected = false;
        assert_eq!(state.resolve(&esc), Pass);
    }

    #[test]
    fn escape_leaves_the_top_layer_without_disturbing_the_dashboard() {
        let esc = key("escape");
        let mut state = KeyState {
            selected: true,
            filtered: true,
            detail: true,
            settings: true,
            picker: true,
            ..Default::default()
        };
        assert_eq!(state.resolve(&esc), Capture(ClosePicker(false)));
        assert_eq!(state.resolve(&key("enter")), Capture(ClosePicker(true)));
        assert_eq!(state.resolve(&key("down")), Capture(StepPicker(1)));
        state.picker = false;
        assert_eq!(state.resolve(&esc), Capture(CloseSettings));
        state.settings = false;
        assert_eq!(state.resolve(&esc), Capture(CloseDetail));
        state.detail = false;
        assert_eq!(state.resolve(&esc), ClearSearch);
    }

    #[test]
    fn drag_note_and_dialog_keep_selection_intact() {
        let esc = key("escape");
        let mut state = KeyState {
            selected: true,
            dragging: true,
            ..Default::default()
        };
        assert_eq!(state.resolve(&esc), Capture(CancelDrag));
        state.dragging = false;
        state.note = true;
        assert_eq!(state.resolve(&esc), CancelNote);
        assert_eq!(state.resolve(&key("ctrl-o")), Pass);
        state.note = false;
        state.dialog = true;
        assert_eq!(state.resolve(&esc), Pass);
        assert_eq!(state.resolve(&key("ctrl-a")), Pass);
    }

    #[test]
    fn recording_a_shortcut_takes_every_key() {
        let state = KeyState {
            recording: true,
            settings: true,
            ..Default::default()
        };
        for stroke in ["escape", "ctrl-,", "ctrl-o", "ctrl-a", "/"] {
            assert_eq!(state.resolve(&key(stroke)), Pass, "{stroke}");
        }
    }

    #[test]
    fn inputs_keep_text_shortcuts_and_tile_keeps_batch_selection() {
        let mut state = KeyState::default();
        for (stroke, action) in [
            ("/", FocusSearch),
            ("ctrl-k", FocusSearch),
            ("ctrl-a", SelectAll),
        ] {
            state.input_focused = false;
            assert_eq!(state.resolve(&key(stroke)), action);
            state.input_focused = true;
            assert_eq!(state.resolve(&key(stroke)), Pass);
        }
        state.input_focused = false;
        state.tile = true;
        assert_eq!(state.resolve(&key("ctrl-a")), SelectAll);
        for stroke in ["/", "ctrl-k", "ctrl-o", "ctrl-,"] {
            assert_eq!(state.resolve(&key(stroke)), Pass);
        }
    }

    #[test]
    fn settings_and_modifiers_gate_dashboard_shortcuts() {
        let mut state = KeyState::default();
        for stroke in [
            "shift-/",
            "ctrl-/",
            "k",
            "ctrl-shift-k",
            "o",
            "ctrl-shift-o",
            "alt-o",
            ",",
            "ctrl-shift-,",
            "alt-,",
            "a",
            "ctrl-shift-a",
            "alt-a",
        ] {
            assert_eq!(state.resolve(&key(stroke)), Pass, "{stroke}");
        }
        assert_eq!(state.resolve(&key("ctrl-o")), ToggleMode);
        assert_eq!(state.resolve(&key("ctrl-,")), ToggleSettings);
        state.settings = true;
        assert_eq!(state.resolve(&key("ctrl-,")), ToggleSettings);
        for stroke in ["ctrl-o", "ctrl-a", "ctrl-k", "/"] {
            assert_eq!(state.resolve(&key(stroke)), Pass);
        }
    }
}
