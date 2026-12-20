mod sessions;

use sessions::Sessions;

use gpui_kit::{
    AppContext, Context, Entity, Pixels, Size, Subscription, Task, Window, WindowBounds,
    component::input::{InputEvent, InputState},
};

use crate::{
    settings::{Layout, Mode, Section, window::fit_size},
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

pub fn window_state(window: &Window) -> WindowBounds {
    // Some backends report Windowed while zoomed. Keep the native restore bounds,
    // not the size of the entire screen, when correcting the state.
    let state = window.window_bounds();
    if window.is_fullscreen() || window.is_simple_fullscreen() {
        WindowBounds::Fullscreen(state.get_bounds())
    } else if window.is_maximized() {
        WindowBounds::Maximized(state.get_bounds())
    } else {
        state
    }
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
    pub hotkey: crate::hotkey::Registration,
    pub peek: crate::peek::Peek,
}

impl Fleetop {
    pub fn reattach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.window = window.window_handle();
        crate::ui::theme::restyle(&self.layout, window, cx);
        Self::watch_close(window, cx);
        self.watch_recorder(window, cx);
    }

    fn watch_close(window: &Window, cx: &Context<Self>) {
        let view = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            view.update(cx, |app, cx| {
                app.closing(window, cx);
                !app.keep_hidden(window, cx)
            })
            .unwrap_or(true)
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
        // An update can quit the app without a native close request.
        cx.on_app_quit(move |app, cx| {
            let _ = app
                .window
                .update(cx, |_, window, _| app.save_window_size(window));
            std::future::ready(())
        })
        .detach();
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
            _shortcut: Self::intercept_shortcuts(cx),
            window: window.window_handle(),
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
            hotkey: crate::hotkey::Registration::new(),
            peek: Default::default(),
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
        // Hiding drops focus without a blur, so recording would keep the shortcut released.
        if let Some(panel) = &mut self.settings {
            panel.recording = false;
        }
        self.sync_hotkey();
        if self.layout.close == crate::settings::CloseAction::Quit {
            cx.quit();
        }
    }

    pub fn save_window_size(&mut self, window: &Window) {
        self.save_window_bounds(window, None);
    }

    pub fn save_window_bounds(&mut self, window: &Window, target: Option<Size<Pixels>>) {
        let mut state = window_state(window);
        if target.is_none() && self.peek.borrows_bounds(state.get_bounds()) {
            return;
        }
        state = self.peek.chosen(state);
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
            let state = self.peek.chosen(window_state(window));
            if let Some(saved) = self.layout.switch_mode(mode, state)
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

    /// Preferences, notes and display names don't change session membership or grouping.
    pub fn edit_preferences(&mut self, edit: impl FnOnce(&mut Layout), cx: &mut Context<Self>) {
        edit(&mut self.layout);
        self.sync_hotkey();
        self.peek.configure();
        self.layout.save();
        cx.notify();
    }

    /// The shortcut hides to the tray, so it only exists while closing does too.
    /// Recording releases it so the old combo can be pressed again.
    pub fn sync_hotkey(&mut self) {
        let recording = self.settings.as_ref().is_some_and(|panel| panel.recording);
        let wanted = self
            .layout
            .window_hotkey
            .as_deref()
            .filter(|_| self.layout.close == crate::settings::CloseAction::Hide && !recording);
        if self.hotkey.set(wanted) {
            self.peek.cancel();
        }
    }

    pub fn edit_layout(&mut self, edit: impl FnOnce(&mut Layout), cx: &mut Context<Self>) {
        edit(&mut self.layout);
        self.sync_visibility(cx);
        self.layout.save();
        cx.notify();
    }
}
