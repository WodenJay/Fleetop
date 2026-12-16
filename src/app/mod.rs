mod sessions;

use sessions::Sessions;

use gpui_kit::{
    AppContext, Context, Entity, Focusable, Keystroke, Modifiers, Subscription, Task, Window,
    component::{
        WindowExt,
        input::{InputEvent, InputState},
    },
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

fn settings_shortcut(stroke: &Keystroke) -> bool {
    stroke.key == "," && has_primary_modifier(stroke)
}

pub struct Fleetop {
    _shortcut: Subscription,
    pub sessions: Sessions<Task<()>>,
    pub search: Entity<InputState>,
    pub updates: Entity<crate::ui::updates::Updates>,
    pub settings: Option<crate::ui::settings::SettingsPanel>,
    pub detail: Option<crate::ui::detail::Detail>,
    pub motion: crate::ui::motion::Motion,
    pub aliases: Vec<String>,
    pub layout: Layout,
}

impl Fleetop {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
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
                cx.notify();
            }
        })
        .detach();
        // No dashboard focus path is guaranteed after dismissing a menu or detail.
        let handle = window.window_handle();
        let input = search.clone();
        let view = cx.weak_entity();
        let shortcut = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != handle || window.has_active_dialog(cx) {
                return;
            }
            let Some(app) = view.upgrade() else { return };
            if settings_shortcut(&event.keystroke) {
                app.update(cx, |app, cx| app.toggle_settings(window, cx));
            } else if mode_shortcut(&event.keystroke, app.read(cx).settings.is_some()) {
                app.update(cx, |app, cx| {
                    let mode = match app.layout.mode {
                        Mode::Cards => Mode::Overview,
                        Mode::Overview => Mode::Cards,
                    };
                    app.set_mode(mode, cx);
                });
            } else if app.read(cx).settings.is_none()
                && search_shortcut(
                    &event.keystroke,
                    input.focus_handle(cx).is_focused(window) || window.has_focused_input(cx),
                )
            {
                input.update(cx, |state, cx| {
                    state.focus(window, cx);
                    state.select_all(window, cx);
                });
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
        let path = crate::UI_SMOKE
            .get()
            .cloned()
            .or_else(dirs::config_dir)
            .map(|dir| dir.join("Fleetop/layout.json"));
        let layout = Layout::open(path);
        crate::ui::theme::restyle(&layout, window, cx);
        cx.observe_window_appearance(window, |app, window, cx| {
            if app.layout.theme == crate::settings::Appearance::System {
                crate::ui::theme::restyle(&app.layout, window, cx);
            }
        })
        .detach();
        Self {
            sessions: Sessions::default(),
            _shortcut: shortcut,
            updates,
            settings: None,
            search,
            detail: None,
            motion: Default::default(),
            aliases: Vec::new(),
            layout,
        }
    }

    pub fn set_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        if mode != self.layout.mode {
            self.detail = None;
            self.motion.switched = Some(std::time::Instant::now());
            self.edit_preferences(|layout| layout.mode = mode, cx);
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
