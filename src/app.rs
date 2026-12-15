use std::{collections::HashMap, path::PathBuf};

use gpui_kit::{AppContext, Context, Entity, Task, Window, component::input::InputState};

use crate::{model::Snapshot, monitor, settings::Layout};

pub struct Section {
    pub name: String,
    pub collapsed: bool,
    pub hosts: Vec<Snapshot>,
}

pub struct Fleetop {
    pub sections: Vec<Section>,
    pub search: Entity<InputState>,
    pub detail: Option<crate::ui::detail::Detail>,
    pub aliases: Vec<String>,
    monitors: HashMap<String, Task<()>>,
    pub layout: Layout,
    layout_path: Option<PathBuf>,
    pub layout_error: Option<String>,
}

impl Fleetop {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Filter…"));
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        cx.spawn(async move |this, cx| {
            let aliases = cx.background_spawn(async { monitor::discover() }).await;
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
        Self {
            sections: Vec::new(),
            search,
            detail: None,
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
            let (tx, rx) = async_channel::bounded(1);
            let worker = cx.background_spawn(monitor::run(name.clone(), tx));
            while let Ok(reading) = rx.recv().await {
                if this
                    .update(cx, |app, cx| {
                        apply(&mut app.sections, reading);
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            if let Err(error) = worker.await {
                eprintln!("{name}: {error}");
            }
        })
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
    *sections = layout.regroup(hosts, |_| false);
}

fn apply(sections: &mut [Section], reading: Snapshot) {
    if let Some(host) = sections
        .iter_mut()
        .flat_map(|s| &mut s.hosts)
        .find(|h| h.alias == reading.alias)
    {
        *host = reading;
    }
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
fn readings_follow_alias_across_reordering_without_restoring_hidden_hosts() {
    let mut sections = crate::samples::fleet();
    sections.reverse();
    sections[0].collapsed = true;
    let alias = sections[0].hosts[1].alias.clone();
    let count = sections[0].hosts.len();
    apply(
        &mut sections,
        Snapshot {
            alias,
            ssh_user: "new-login".into(),
            ..Default::default()
        },
    );
    apply(
        &mut sections,
        Snapshot {
            alias: "hidden".into(),
            ..Default::default()
        },
    );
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
