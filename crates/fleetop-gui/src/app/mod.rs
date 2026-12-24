mod sessions;
mod update;
pub mod window;

use sessions::Sessions;

use gpui_kit::{
    AppContext, Context, Entity, Subscription, Task, Window,
    component::input::{InputEvent, InputState},
};

use crate::{
    settings::{Layout, Mode, window::fit_size},
    ssh,
    ui::settings::SettingsPanel,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub devices: usize,
    pub free: usize,
    pub mine: usize,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub online: usize,
    pub vendors: std::collections::BTreeMap<crate::model::Vendor, Counts>,
    pub unreachable: usize,
}

impl Totals {
    pub fn observe_devices(&mut self, host: &crate::model::Snapshot) {
        for gpu in &host.gpus {
            let group = self.vendors.entry(gpu.id.vendor).or_default();
            group.devices += 1;
            group.free += usize::from(gpu.idle());
            group.mine += usize::from(gpu.used_by(&host.ssh_user));
        }
    }

    pub fn nvidia_only(&self) -> bool {
        self.vendors
            .keys()
            .all(|v| *v == crate::model::Vendor::Nvidia)
    }

    pub fn nvidia(&self) -> Counts {
        self.vendors
            .get(&crate::model::Vendor::Nvidia)
            .copied()
            .unwrap_or_default()
    }
}

pub fn totals<'a>(hosts: impl Iterator<Item = &'a crate::model::Snapshot>) -> Totals {
    let mut counts = Totals::default();
    for host in hosts {
        if host.live() {
            counts.online += 1;
            counts.observe_devices(host);
        } else if host.failure.is_some() {
            counts.unreachable += 1;
        }
    }
    counts
}

pub struct Fleetop {
    _shortcut: Subscription,
    pub main: window::MainWindow,
    /// When the app last went to the background, or started.
    pub last_shown: std::time::Instant,
    pub sessions: Sessions<Task<()>>,
    pub search: Entity<InputState>,
    pub updates: Entity<crate::ui::updates::Updates>,
    pub settings: Option<SettingsPanel>,
    pub overlays: crate::ui::overlays::Overlays,
    pub motion: crate::ui::motion::Motion,
    pub aliases: Vec<String>,
    pub layout: Layout,
    pub selection: crate::ui::selection::Selection,
    pub hotkey: crate::hotkey::Registration,
    pub peek: crate::peek::Peek,
}

impl Fleetop {
    pub fn new(
        layout: Layout,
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
        cx.spawn(async move |this, cx| {
            let aliases = cx.background_spawn(async { ssh::discover() }).await;
            let _ = this.update(cx, |app, cx| {
                app.aliases = aliases;
                app.sync_visibility(cx);
                app.sessions.resume_alerts(resume.alerts);
                cx.notify();
            });
        })
        .detach();
        crate::ui::theme::restyle(&layout, window, cx);
        Self {
            sessions: Sessions::default(),
            _shortcut: Self::intercept_shortcuts(cx),
            main: window::MainWindow::new(window),
            last_shown: std::time::Instant::now(),
            updates,
            settings: None,
            search,
            overlays: Default::default(),
            motion: Default::default(),
            aliases: Vec::new(),
            layout,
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
            self.sync_visibility(cx);
        }
        cx.notify();
    }
}
