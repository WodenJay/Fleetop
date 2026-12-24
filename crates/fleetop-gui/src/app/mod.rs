mod sessions;
mod update;
pub mod window;

use sessions::Sessions;

use gpui_kit::{
    AppContext, Context, Entity, Subscription, Window,
    component::input::{InputEvent, InputState},
};

use crate::{
    settings::{Layout, Mode, window::fit_size},
    ui::settings::SettingsPanel,
};

pub use fleetop_core::summary::{Counts, Totals, totals};

pub struct Fleetop {
    _shortcut: Subscription,
    pub main: window::MainWindow,
    /// When the app last went to the background, or started.
    pub last_shown: std::time::Instant,
    pub sessions: Sessions,
    pub search: Entity<InputState>,
    pub filters: crate::ui::FilterPanel,
    pub updates: Entity<crate::ui::updates::Updates>,
    pub settings: Option<SettingsPanel>,
    pub overlays: crate::ui::overlays::Overlays,
    pub motion: crate::ui::motion::Motion,
    pub aliases: Vec<String>,
    pub layout: Layout,
    pub selection: crate::ui::selection::Selection,
    pub users: crate::ui::Users,
    pub hotkey: crate::hotkey::Registration,
    pub peek: crate::peek::Peek,
}

impl Fleetop {
    pub fn new(
        mut layout: Layout,
        resume: crate::update::Resume,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::watch_close(window, cx);
        let updates =
            cx.new(|cx| crate::ui::updates::Updates::new(layout.updates, resume.error, cx));
        cx.observe(&updates, |_, _, cx| cx.notify()).detach();
        Self::watch_updates(&updates, cx);
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .clean_on_escape()
                .placeholder("Filter hosts, users, commands…")
        });
        cx.subscribe(&search, |app, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                app.overlays.cards_rebuilt();
            }
            cx.notify();
        })
        .detach();
        // An update can quit the app without a native close request.
        cx.on_app_quit(move |app, cx| {
            let _ = app
                .main
                .handle()
                .update(cx, |_, window, _| app.save_window_size(window));
            std::future::ready(())
        })
        .detach();
        if layout.attach() {
            Self::subscribe(cx);
        }
        crate::ui::theme::restyle(&layout, window, cx);
        Self {
            sessions: Sessions::default(),
            _shortcut: Self::intercept_shortcuts(cx),
            main: window::MainWindow::new(window),
            last_shown: std::time::Instant::now(),
            updates,
            settings: None,
            search,
            filters: crate::ui::FilterPanel::new(window, cx),
            overlays: Default::default(),
            motion: Default::default(),
            aliases: Vec::new(),
            layout,
            selection: Default::default(),
            users: Default::default(),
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

    pub fn set_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if mode != self.layout.mode {
            self.overlays.cards_rebuilt();
            self.motion.switched = Some(std::time::Instant::now());
            let state = window::state(window);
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

    /// Preferences, notes and display names don't change session membership or grouping.
    pub fn edit_preferences(&mut self, edit: impl FnOnce(&mut Layout), cx: &mut Context<Self>) {
        self.layout.commit(edit);
        self.sync_hotkey();
        self.peek.configure();
        cx.notify();
    }

    /// The shortcut hides to the tray, so it only exists while closing does too.
    /// Recording releases it so the old combo can be pressed again.
    pub fn sync_hotkey(&mut self) {
        let recording = self.settings.as_ref().is_some_and(SettingsPanel::recording);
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
        self.layout.commit(edit);
        if self.layout.error.is_none() {
            self.motion.retain_visible(&self.layout);
            self.selection.retain_visible(&self.layout);
            self.sessions.regroup(&mut self.layout);
        }
        cx.notify();
    }
}
