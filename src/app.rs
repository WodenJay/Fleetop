use std::time::Duration;

use gpui_kit::{AppContext, Context, Entity, Window, component::input::InputState};

use crate::{model::Snapshot, samples};

pub struct Section {
    pub name: String,
    pub collapsed: bool,
    pub hosts: Vec<Snapshot>,
}

pub struct Fleetop {
    pub sections: Vec<Section>,
    pub search: Entity<InputState>,
    pub detail: Option<crate::ui::detail::Detail>,
}

impl Fleetop {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Filter…"));
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        cx.spawn(async move |this, cx| {
            for tick in 61.. {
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
        Self {
            sections: samples::fleet(),
            search,
            detail: None,
        }
    }
}
