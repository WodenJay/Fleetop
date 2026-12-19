mod sessions;

use sessions::Sessions;

use gpui_kit::{
    AppContext, Bounds, Context, Entity, Focusable, Keystroke, Modifiers, Pixels, Point, Size,
    Subscription, Task, Window, WindowBounds,
    component::{
        WindowExt,
        input::{InputEvent, InputState},
    },
    px, size,
};

use crate::{
    settings::{Layout, Mode, Section},
    ssh,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub online: usize,
    pub devices: usize,
    pub free: usize,
    pub mine: usize,
    pub unreachable: usize,
}

pub fn totals(sections: &[Section]) -> Totals {
    host_totals(sections.iter().flat_map(|s| &s.hosts))
}

pub fn host_totals<'a>(hosts: impl Iterator<Item = &'a crate::model::Snapshot>) -> Totals {
    let mut counts = Totals::default();
    for host in hosts {
        if host.live() {
            counts.online += 1;
            counts.devices += host.gpus.len();
            counts.free += host.free_gpus();
            counts.mine += host.gpus_used_by_login();
        } else if host.failure.is_some() {
            counts.unreachable += 1;
        }
    }
    counts
}

fn has_primary_modifier(stroke: &Keystroke) -> bool {
    stroke.modifiers == Modifiers::control()
        || (cfg!(target_os = "macos") && stroke.modifiers == Modifiers::command())
}

fn search_shortcut(stroke: &Keystroke, editing: bool) -> bool {
    !editing
        && match stroke.key.as_str() {
            "/" => stroke.modifiers == Modifiers::none(),
            "k" => has_primary_modifier(stroke),
            _ => false,
        }
}

fn mode_shortcut(stroke: &Keystroke, settings_open: bool) -> bool {
    !settings_open && stroke.key == "o" && has_primary_modifier(stroke)
}

fn select_all_shortcut(stroke: &Keystroke) -> bool {
    stroke.key == "a" && has_primary_modifier(stroke)
}

fn settings_shortcut(stroke: &Keystroke) -> bool {
    stroke.key == "," && has_primary_modifier(stroke)
}

pub const MIN_WINDOW_SIZE: Size<Pixels> = size(px(440.), px(320.));

fn window_state(window: &Window) -> WindowBounds {
    // Some backends return Windowed restore bounds even while zoomed or fullscreen.
    if window.is_fullscreen() || window.is_simple_fullscreen() {
        WindowBounds::Fullscreen(window.bounds())
    } else if window.is_maximized() {
        WindowBounds::Maximized(window.bounds())
    } else {
        window.window_bounds()
    }
}

fn fit_size(
    saved: Size<Pixels>,
    origin: Point<Pixels>,
    work: Bounds<Pixels>,
) -> Option<Size<Pixels>> {
    let available = size(work.right() - origin.x, work.bottom() - origin.y);
    if !work.contains(&origin)
        || available.width < MIN_WINDOW_SIZE.width
        || available.height < MIN_WINDOW_SIZE.height
    {
        return None;
    }
    Some(saved.max(&MIN_WINDOW_SIZE).min(&available))
}

pub struct Fleetop {
    _shortcut: Subscription,
    pub window: gpui_kit::AnyWindowHandle,
    pub last_bounds: Option<WindowBounds>,
    pub sessions: Sessions<Task<()>>,
    pub search: Entity<InputState>,
    pub updates: Entity<crate::ui::updates::Updates>,
    pub settings: Option<crate::ui::settings::SettingsPanel>,
    pub detail: Option<crate::ui::detail::Detail>,
    pub motion: crate::ui::motion::Motion,
    pub aliases: Vec<String>,
    pub layout: Layout,
    /// Host whose `…` menu is open, so its hover-only actions stay shown.
    /// Cleared on filter and mode changes: an unmounted menu never reports closing.
    pub menu_host: Option<String>,
    pub note_editor: Option<crate::ui::notes::Editor>,
    pub selection: crate::ui::selection::Selection,
}

impl Fleetop {
    pub fn reattach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.window = window.window_handle();
        crate::ui::theme::restyle(&self.layout, window, cx);
        Self::watch_close(window, cx);
    }

    fn watch_close(window: &Window, cx: &Context<Self>) {
        let view = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            let _ = view.update(cx, |app, cx| app.closing(window, cx));
            true
        });
    }

    pub fn new(layout: Layout, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::watch_close(window, cx);
        let updates = cx.new(crate::ui::updates::Updates::new);
        cx.observe(&updates, |_, _, cx| cx.notify()).detach();
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .clean_on_escape()
                .placeholder("Filter hosts, users, commands…")
        });
        cx.subscribe(&search, |app, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                app.detail = None;
                app.menu_host = None;
            }
            cx.notify();
        })
        .detach();
        // No dashboard focus path is guaranteed after dismissing a menu or detail.
        let handle = window.window_handle();
        // An update can quit the app without a native close request.
        cx.on_app_quit(move |app, cx| {
            let _ = app
                .window
                .update(cx, |_, window, _| app.save_window_size(window));
            std::future::ready(())
        })
        .detach();
        let input = search.clone();
        let view = cx.weak_entity();
        let shortcut = cx.intercept_keystrokes(move |event, window, cx| {
            let Some(app) = view.upgrade() else { return };
            if window.window_handle() != app.read(cx).window || window.has_active_dialog(cx) {
                return;
            }
            if app.read(cx).note_editor.is_some() {
                if event.keystroke.key == "escape" {
                    app.update(cx, |app, cx| {
                        app.note_editor = None;
                        cx.notify();
                    });
                    window.prevent_default();
                    cx.stop_propagation();
                }
                return;
            }
            let editing = input.focus_handle(cx).is_focused(window) || window.has_focused_input(cx);
            // A filter clears before the selection. Tile has no search to clear.
            let clears_search = !app.read(cx).layout.tile
                && (input.focus_handle(cx).is_focused(window)
                    || !input.read(cx).value().is_empty());
            // Menus still see this Esc. The dashboard may have no focus path to catch it.
            if event.keystroke.key == "escape"
                && !clears_search
                && app.update(cx, |app, cx| app.escape_selection(cx))
            {
                return;
            }
            // Inputs keep Ctrl/Cmd+A for their own text.
            if select_all_shortcut(&event.keystroke)
                && app.read(cx).settings.is_none()
                && app.read(cx).detail.is_none()
                && !editing
            {
                app.update(cx, |app, cx| app.select_all(cx));
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
            if app.read(cx).layout.tile {
                return;
            }
            if event.keystroke.key == "escape"
                && app.read(cx).settings.is_none()
                && (input.focus_handle(cx).is_focused(window)
                    || (app.read(cx).detail.is_none() && !input.read(cx).value().is_empty()))
            {
                input.update(cx, |state, cx| state.set_value("", window, cx));
                window.blur(cx);
            } else if settings_shortcut(&event.keystroke) {
                app.update(cx, |app, cx| app.toggle_settings(window, cx));
            } else if mode_shortcut(&event.keystroke, app.read(cx).settings.is_some()) {
                app.update(cx, |app, cx| {
                    let mode = match app.layout.mode {
                        Mode::Cards => Mode::Overview,
                        Mode::Overview => Mode::Cards,
                    };
                    app.set_mode(mode, window, cx);
                });
            } else if app.read(cx).settings.is_none() && search_shortcut(&event.keystroke, editing)
            {
                app.update(cx, |app, cx| app.focus_search(window, cx));
            } else {
                return;
            }
            window.prevent_default();
            cx.stop_propagation();
        });
        cx.spawn(async move |this, cx| {
            let aliases = cx.background_spawn(async { ssh::discover() }).await;
            let _ = this.update(cx, |app, cx| {
                app.aliases = aliases;
                app.sync_visibility(cx);
                cx.notify();
            });
        })
        .detach();
        crate::ui::theme::restyle(&layout, window, cx);
        Self {
            sessions: Sessions::default(),
            _shortcut: shortcut,
            window: handle,
            last_bounds: None,
            updates,
            settings: None,
            search,
            detail: None,
            motion: Default::default(),
            aliases: Vec::new(),
            layout,
            menu_host: None,
            note_editor: None,
            selection: Default::default(),
        }
    }

    pub fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |state, cx| {
            state.focus(window, cx);
            state.select_all(window, cx);
        });
        cx.notify();
    }

    /// Without a tray the app quits anyway once its last window closes.
    pub fn closing(&mut self, window: &Window, cx: &mut gpui_kit::App) {
        self.save_window_size(window);
        if self.layout.close == crate::settings::CloseAction::Quit {
            cx.quit();
        }
    }

    pub fn save_window_size(&mut self, window: &Window) {
        self.save_window_bounds(window, None);
    }

    pub fn save_window_bounds(&mut self, window: &Window, target: Option<Size<Pixels>>) {
        let mut state = window_state(window);
        // Native resize can complete after the final animation frame.
        if let (WindowBounds::Windowed(bounds), Some(size)) = (&mut state, target) {
            bounds.size = size;
        }
        self.last_bounds = Some(state);
        if self.layout.remember_windowed_size(state) || target.is_some() {
            self.layout.save();
        }
    }

    pub fn set_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if mode != self.layout.mode {
            self.detail = None;
            self.menu_host = None;
            self.motion.switched = Some(std::time::Instant::now());
            if let Some(saved) = self.layout.switch_mode(mode, window_state(window))
                && let Some(display) = window.display(cx)
                && let Some(target) =
                    fit_size(saved, window.bounds().origin, display.visible_bounds())
            {
                window.resize(target);
            }
            self.layout.save();
            cx.notify();
        }
    }

    pub fn restore(&mut self, alias: &str, cx: &mut Context<Self>) {
        self.edit_layout(
            |layout| {
                layout.hidden.remove(alias);
            },
            cx,
        );
    }

    fn sync_visibility(&mut self, cx: &mut Context<Self>) {
        self.motion.retain_visible(&self.layout);
        self.selection.retain_visible(&self.layout);
        self.sessions
            .sync(&self.aliases, &mut self.layout, |alias| {
                Self::start(alias, cx)
            });
    }

    pub fn retry(&mut self, alias: &str, cx: &mut Context<Self>) {
        if self.sessions.retry(alias, |alias| Self::start(alias, cx)) {
            cx.notify();
        }
    }

    pub fn retry_all(&mut self, cx: &mut Context<Self>) {
        self.sessions.retry_all(|alias| Self::start(alias, cx));
        cx.notify();
    }

    /// Save a preference that leaves the shown hosts unchanged.
    pub fn edit_preferences(&mut self, edit: impl FnOnce(&mut Layout), cx: &mut Context<Self>) {
        edit(&mut self.layout);
        self.layout.save();
        cx.notify();
    }

    pub fn edit_layout(&mut self, edit: impl FnOnce(&mut Layout), cx: &mut Context<Self>) {
        edit(&mut self.layout);
        self.sync_visibility(cx);
        self.layout.save();
        cx.notify();
    }
}

#[test]
fn restore_fits_the_remaining_work_area_on_a_secondary_display() {
    use gpui_kit::{Bounds, point, px, size};
    let work = Bounds::new(point(px(-1600.), px(40.)), size(px(1600.), px(960.)));
    assert_eq!(
        fit_size(size(px(1200.), px(800.)), point(px(-720.), px(400.)), work),
        Some(size(px(720.), px(600.)))
    );
    for origin in [point(px(-200.), px(400.)), point(px(-900.), px(0.))] {
        assert_eq!(fit_size(size(px(800.), px(600.)), origin, work), None);
    }
}

#[test]
fn search_keys_leave_editors_and_modified_slash_alone() {
    for key in ["/", "ctrl-k"] {
        let stroke = gpui_kit::Keystroke::parse(key).unwrap();
        assert!(search_shortcut(&stroke, false));
        assert!(!search_shortcut(&stroke, true));
    }
    for key in ["shift-/", "ctrl-/", "k", "ctrl-shift-k"] {
        assert!(!search_shortcut(
            &gpui_kit::Keystroke::parse(key).unwrap(),
            false
        ));
    }
}

#[test]
fn overview_key_only_switches_outside_settings() {
    let parse = |key| Keystroke::parse(key).unwrap();
    assert!(mode_shortcut(&parse("ctrl-o"), false));
    assert!(!mode_shortcut(&parse("ctrl-o"), true));
    for key in ["o", "ctrl-shift-o", "alt-o"] {
        assert!(!mode_shortcut(&parse(key), false));
    }
}

#[test]
fn settings_key_needs_the_primary_modifier() {
    let parse = |key| gpui_kit::Keystroke::parse(key).unwrap();
    assert!(settings_shortcut(&parse("ctrl-,")));
    for key in [",", "ctrl-shift-,", "alt-,"] {
        assert!(!settings_shortcut(&parse(key)));
    }
}

#[test]
fn select_all_key_needs_the_primary_modifier() {
    let parse = |key| Keystroke::parse(key).unwrap();
    assert!(select_all_shortcut(&parse("ctrl-a")));
    for key in ["a", "ctrl-shift-a", "alt-a"] {
        assert!(!select_all_shortcut(&parse(key)));
    }
}
