use std::{path::PathBuf, time::Duration};

use gpui_kit::{AppContext, Context, Entity, Window, component::input::InputState};

use crate::{model::Snapshot, samples, settings::Layout};

pub struct Section {
    pub name: String,
    pub collapsed: bool,
    pub hosts: Vec<Snapshot>,
}

pub struct Fleetop {
    pub sections: Vec<Section>,
    pub search: Entity<InputState>,
    pub layout: Layout,
    layout_path: Option<PathBuf>,
    pub layout_error: Option<String>,
}

impl Fleetop {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Filter…"));
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        cx.spawn(async move |this, cx| {
            for tick in 1.. {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this
                    .update(cx, |app, cx| {
                        samples::refresh(&mut app.sections, tick);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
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
        let mut app = Self {
            sections: samples::fleet(),
            search,
            layout,
            layout_path,
            layout_error,
        };
        app.regroup();
        app
    }

    pub fn regroup(&mut self) {
        let hosts = self.sections.drain(..).flat_map(|s| s.hosts).collect();
        self.sections = self.layout.regroup(hosts, |_| false);
    }

    pub fn edit_layout(&mut self, edit: impl FnOnce(&mut Layout), cx: &mut Context<Self>) {
        edit(&mut self.layout);
        self.regroup();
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
