use std::{
    collections::HashMap,
    path::PathBuf,
    time::{Duration, Instant},
};

use gpui_kit::{
    AppContext, Context, Entity, Focusable, Keystroke, Modifiers, Subscription, Task, Window,
    component::{
        WindowExt,
        input::{InputEvent, InputState},
    },
};

use crate::{
    model::Snapshot,
    monitor,
    settings::{Layout, Section},
    ssh,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub online: usize,
    pub devices: usize,
    pub mine: usize,
    pub unreachable: usize,
}

pub fn totals(sections: &[Section]) -> Totals {
    let mut counts = Totals::default();
    for host in sections.iter().flat_map(|s| &s.hosts) {
        if host.live() {
            counts.online += 1;
            counts.devices += host.gpus.len();
            counts.mine += host.gpus_used_by_login();
        } else if host.failure.is_some() {
            counts.unreachable += 1;
        }
    }
    counts
}

fn search_shortcut(stroke: &Keystroke, editing: bool) -> bool {
    !editing
        && match stroke.key.as_str() {
            "/" => stroke.modifiers == Modifiers::none(),
            "k" => {
                stroke.modifiers == Modifiers::control()
                    || (cfg!(target_os = "macos") && stroke.modifiers == Modifiers::command())
            }
            _ => false,
        }
}

pub struct Fleetop {
    _shortcut: Subscription,
    pub sections: Vec<Section>,
    pub search: Entity<InputState>,
    pub updates: Entity<crate::ui::updates::Updates>,
    pub detail: Option<crate::ui::detail::Detail>,
    pub motion: crate::ui::motion::Motion,
    pub aliases: Vec<String>,
    monitors: HashMap<String, Task<()>>,
    pub layout: Layout,
    layout_path: Option<PathBuf>,
    pub layout_error: Option<String>,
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
        let shortcut = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != handle
                || window.has_active_dialog(cx)
                || !search_shortcut(
                    &event.keystroke,
                    input.focus_handle(cx).is_focused(window) || window.has_focused_input(cx),
                )
            {
                return;
            }
            input.update(cx, |state, cx| {
                state.focus(window, cx);
                state.select_all(window, cx);
            });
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
        let path = dirs::config_dir().map(|dir| dir.join("Fleetop/layout.json"));
        let (layout, layout_path, layout_error) = match path {
            Some(path) => match Layout::load(&path) {
                Ok(layout) => (layout, Some(path), None),
                Err(e) => (
                    Layout::default(),
                    None,
                    Some(format!("Cannot load layout: {e}")),
                ),
            },
            None => (
                Layout::default(),
                None,
                Some("No settings directory".into()),
            ),
        };
        layout.theme.apply(window, cx);
        cx.observe_window_appearance(window, |app, window, cx| {
            if app.layout.theme == crate::settings::Appearance::System {
                app.layout.theme.apply(window, cx);
            }
        })
        .detach();
        Self {
            sections: Vec::new(),
            _shortcut: shortcut,
            updates,
            search,
            detail: None,
            motion: Default::default(),
            aliases: Vec::new(),
            monitors: HashMap::new(),
            layout,
            layout_path,
            layout_error,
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
        sync_sessions(
            &self.aliases,
            &mut self.layout,
            &mut self.sections,
            &mut self.monitors,
            |alias| Self::start(alias, cx),
        );
    }

    fn start(alias: &str, cx: &mut Context<Self>) -> Task<()> {
        let name = alias.to_owned();
        cx.spawn(async move |this, cx| {
            loop {
                let (tx, rx) = async_channel::bounded(1);
                let worker = cx.background_spawn(monitor::run(name.clone(), tx));
                while let Ok(reading) = rx.recv().await {
                    if this
                        .update(cx, |app, cx| {
                            apply_host_update(
                                &mut app.sections,
                                &mut app.layout,
                                &name,
                                Ok(reading),
                            );
                            cx.notify();
                        })
                        .is_err()
                    {
                        return;
                    }
                }
                let Err(error) = worker.await else { return };
                let Ok(Some(retry_at)) = this.update(cx, |app, cx| {
                    let retry_at = apply_host_update(
                        &mut app.sections,
                        &mut app.layout,
                        &name,
                        Err(error.to_string()),
                    );
                    cx.notify();
                    retry_at
                }) else {
                    return;
                };
                while Instant::now() < retry_at {
                    cx.background_executor()
                        .timer(
                            retry_at
                                .saturating_duration_since(Instant::now())
                                .min(Duration::from_secs(1)),
                        )
                        .await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        return;
                    }
                }
            }
        })
    }

    pub fn retry(&mut self, alias: &str, cx: &mut Context<Self>) {
        if let Some(failure) = self
            .sections
            .iter_mut()
            .flat_map(|s| &mut s.hosts)
            .find(|host| host.alias == alias)
            .and_then(|host| host.failure.as_mut())
            && failure.can_retry_now()
        {
            failure.retry_now();
            self.monitors.insert(alias.into(), Self::start(alias, cx));
            cx.notify();
        }
    }

    pub fn edit_layout(&mut self, edit: impl FnOnce(&mut Layout), cx: &mut Context<Self>) {
        edit(&mut self.layout);
        self.sync_visibility(cx);
        if let Some(path) = &self.layout_path {
            self.layout_error = self
                .layout
                .save(path)
                .err()
                .map(|e| format!("Cannot save layout: {e}"));
        }
        cx.notify();
    }
}

fn sync_sessions<T>(
    aliases: &[String],
    layout: &mut Layout,
    sections: &mut Vec<Section>,
    monitors: &mut HashMap<String, T>,
    mut start: impl FnMut(&str) -> T,
) {
    // A task owns the entire retry loop, including the current SSH worker.
    monitors.retain(|alias, _| !layout.hidden.contains(alias));
    let mut hosts: Vec<_> = sections
        .drain(..)
        .flat_map(|s| s.hosts)
        .filter(|h| monitors.contains_key(&h.alias))
        .collect();
    for alias in aliases {
        if !layout.hidden.contains(alias) && !monitors.contains_key(alias) {
            monitors.insert(alias.clone(), start(alias));
            hosts.push(Snapshot {
                alias: alias.clone(),
                ..Default::default()
            });
        }
    }
    *sections = layout.regroup(hosts);
}

fn apply_host_update(
    sections: &mut Vec<Section>,
    layout: &mut Layout,
    alias: &str,
    update: Result<Snapshot, String>,
) -> Option<Instant> {
    let host = sections
        .iter_mut()
        .flat_map(|s| &mut s.hosts)
        .find(|h| h.alias == alias)?;
    let moved = host.failure.is_some() != update.is_err();
    let retry_at = match update {
        Ok(reading) => {
            host.observe(reading);
            None
        }
        Err(error) => host.fail(error),
    };
    if moved {
        let hosts = sections.drain(..).flat_map(|s| s.hosts).collect();
        *sections = layout.regroup(hosts);
    }
    retry_at
}

#[test]
fn hidden_sessions_stop_and_stay_stopped_until_restored() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("layout.json");
    let aliases = ["train".into(), "eval".into()];
    let mut sessions = HashMap::new();
    let mut sections = vec![];
    let mut layout = Layout::default();
    layout.place("train", crate::settings::PINNED, None);
    layout.rename("train", "Lab GPU");
    let (started, events) = async_channel::unbounded();
    let start = |alias: &str| {
        let (tx, rx) = async_channel::bounded::<()>(1);
        started.try_send((alias.to_owned(), rx)).unwrap();
        tx
    };
    sync_sessions(&aliases, &mut layout, &mut sections, &mut sessions, start);
    let (_, train) = events.try_recv().unwrap();
    let (_, eval) = events.try_recv().unwrap();
    apply_host_update(&mut sections, &mut layout, "train", Err("offline".into()));
    layout.hidden.insert("train".into());
    sync_sessions(&aliases, &mut layout, &mut sections, &mut sessions, start);
    assert!(train.is_closed());
    assert!(!eval.is_closed());
    assert_eq!(sections.iter().flat_map(|s| &s.hosts).count(), 1);
    layout.save(&path).unwrap();
    let mut layout = Layout::load(&path).unwrap();
    sessions.clear();
    sections.clear();
    sync_sessions(&aliases, &mut layout, &mut sections, &mut sessions, start);
    assert_eq!(events.try_recv().unwrap().0, "eval");
    assert!(events.is_empty());
    layout.hidden.remove("train");
    sync_sessions(&aliases, &mut layout, &mut sections, &mut sessions, start);
    assert_eq!(events.try_recv().unwrap().0, "train");
    assert_eq!(sections[0].hosts[0].alias, "train");
    assert_eq!(layout.display_name("train"), "Lab GPU");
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
fn totals_follow_shared_devices_outages_and_visibility() {
    let mut layout = Layout::default();
    let aliases = ["lab-a100-01".into(), "titan".into()];
    let mut sections = vec![];
    let mut sessions = HashMap::new();
    sync_sessions(&aliases, &mut layout, &mut sections, &mut sessions, |_| ());
    let mut shared = crate::samples::training();
    for user in ["lee", "sam"] {
        shared.gpus[0]
            .allocations
            .as_mut()
            .unwrap()
            .push(crate::model::Allocation {
                user: user.into(),
                mib: 1,
            });
    }
    apply_host_update(&mut sections, &mut layout, &aliases[0], Ok(shared));
    let live = Totals {
        online: 1,
        devices: 2,
        mine: 2,
        unreachable: 0,
    };
    assert_eq!(totals(&sections), live);
    apply_host_update(
        &mut sections,
        &mut layout,
        &aliases[0],
        Err("offline".into()),
    );
    assert_eq!(
        totals(&sections),
        Totals {
            unreachable: 1,
            ..Default::default()
        }
    );
    apply_host_update(
        &mut sections,
        &mut layout,
        &aliases[0],
        Ok(crate::samples::training()),
    );
    assert_eq!(totals(&sections), live);
    let mut finished = crate::samples::training();
    finished.processes = Some(vec![]);
    for gpu in &mut finished.gpus {
        gpu.allocations = Some(vec![]);
    }
    apply_host_update(&mut sections, &mut layout, &aliases[0], Ok(finished));
    assert_eq!(totals(&sections), Totals { mine: 0, ..live });
    layout.hidden.insert(aliases[0].clone());
    sync_sessions(&aliases, &mut layout, &mut sections, &mut sessions, |_| ());
    assert_eq!(totals(&sections), Totals::default());
}

#[test]
fn only_two_retries_are_scheduled_per_outage() {
    let mut layout = Layout::default();
    let host = crate::samples::training();
    let alias = host.alias.clone();
    let mut sections = layout.regroup(vec![host]);
    let failure = || Err("offline".into());
    for _ in 0..2 {
        let now = Instant::now();
        let retry = apply_host_update(&mut sections, &mut layout, &alias, failure()).unwrap();
        assert!(retry >= now + Duration::from_secs(30));
        assert!(retry <= Instant::now() + Duration::from_secs(30));
    }
    assert!(apply_host_update(&mut sections, &mut layout, &alias, failure()).is_none());
    apply_host_update(
        &mut sections,
        &mut layout,
        &alias,
        Ok(crate::samples::training()),
    );
    assert!(apply_host_update(&mut sections, &mut layout, &alias, failure()).is_some());
}

#[test]
fn outages_keep_only_the_failed_alias_stale_until_its_next_frame() {
    let mut layout = Layout::default();
    let mut sections = layout.regroup(vec![
        Snapshot {
            alias: "a".into(),
            ..Default::default()
        },
        Snapshot {
            alias: "b".into(),
            ..Default::default()
        },
    ]);
    let failure = || Err("Permission denied".into());
    let sample = |alias: &str, percent| {
        Ok(Snapshot {
            alias: alias.into(),
            last_seen: Some(time::OffsetDateTime::UNIX_EPOCH),
            cpu_percent: Some(percent),
            ..Default::default()
        })
    };
    apply_host_update(&mut sections, &mut layout, "a", failure());
    let initial = &sections.last().unwrap().hosts[0];
    assert_eq!(initial.failure.as_ref().unwrap().error, "Permission denied");
    assert!(initial.last_seen.is_none());
    apply_host_update(&mut sections, &mut layout, "a", sample("a", 42));
    apply_host_update(&mut sections, &mut layout, "a", failure());
    apply_host_update(&mut sections, &mut layout, "b", sample("b", 60));
    let offline = sections.last().unwrap();
    assert_eq!(offline.name, crate::settings::UNREACHABLE);
    assert_eq!(offline.hosts[0].cpu_percent, Some(42));
    assert_eq!(
        offline.hosts[0].last_seen,
        Some(time::OffsetDateTime::UNIX_EPOCH)
    );
    let live: Vec<_> = sections
        .iter()
        .flat_map(|s| &s.hosts)
        .filter(|h| h.live())
        .map(|h| h.cpu_percent)
        .collect();
    assert_eq!(live, [Some(60)]);
    apply_host_update(&mut sections, &mut layout, "a", sample("a", 28));
    let recovered = &sections[1].hosts[0];
    assert!(recovered.live());
    assert_eq!(recovered.cpu_percent, Some(28));
    assert_eq!(
        recovered
            .cpu_history
            .iter()
            .map(|s| s.value)
            .collect::<Vec<_>>(),
        [Some(42.), None, Some(28.)]
    );
    assert_eq!(sections.len(), 2);
}

#[test]
fn charts_retain_sixty_seconds_by_device_across_missing_readings() {
    use crate::model::{Gpu, Memory};
    let mut layout = Layout::default();
    let mut sections = layout.regroup(vec![Snapshot {
        alias: "lab".into(),
        ..Default::default()
    }]);
    for t in (0..=62).chain([65]) {
        let mut gpus = vec![Gpu {
            index: 1,
            utilization: Some(90),
            ..Default::default()
        }];
        if t != 61 {
            gpus.push(Gpu {
                index: 2,
                utilization: Some(t),
                memory: Memory {
                    used_mib: (t != 62).then_some(500),
                    total_mib: Some(2000),
                },
                ..Default::default()
            });
        }
        if t == 65 {
            gpus.reverse();
        }
        apply_host_update(
            &mut sections,
            &mut layout,
            "lab",
            Ok(Snapshot {
                alias: "lab".into(),
                last_seen: Some(time::OffsetDateTime::from_unix_timestamp(t.into()).unwrap()),
                cpu_percent: Some(t),
                gpus,
                ..Default::default()
            }),
        );
    }
    let host = sections.iter().flat_map(|s| &s.hosts).next().unwrap();
    assert_eq!(host.cpu_history.len(), 58);
    assert_eq!(host.cpu_history[0].value, Some(6.));
    let device = &host.gpus[0];
    assert_eq!(
        device.utilization_history[54..]
            .iter()
            .map(|s| s.value)
            .collect::<Vec<_>>(),
        [Some(60.), None, Some(62.), Some(65.)]
    );
    assert_eq!(
        device.memory_history[54..]
            .iter()
            .map(|s| s.value)
            .collect::<Vec<_>>(),
        [Some(25.), None, None, Some(25.)]
    );
    assert_eq!(host.gpus[1].utilization_history[55].value, Some(90.));
}

#[test]
fn readings_follow_alias_across_reordering_without_restoring_hidden_hosts() {
    let mut sections = vec![crate::samples::section()];
    sections[0].hosts.reverse();
    sections[0].collapsed = true;
    let alias = sections[0].hosts[1].alias.clone();
    let count = sections[0].hosts.len();
    let mut layout = Layout::default();
    for name in [alias.as_str(), "hidden"] {
        apply_host_update(
            &mut sections,
            &mut layout,
            name,
            Ok(Snapshot {
                alias: name.to_owned(),
                ssh_user: "new-login".into(),
                ..Default::default()
            }),
        );
    }
    assert!(sections[0].collapsed);
    assert_eq!(sections[0].hosts[1].ssh_user, "new-login");
    assert_eq!(sections[0].hosts.len(), count);
    assert!(
        !sections
            .iter()
            .flat_map(|s| &s.hosts)
            .any(|h| h.alias == "hidden")
    );
}
