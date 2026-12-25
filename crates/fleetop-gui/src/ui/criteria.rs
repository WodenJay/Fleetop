use super::{dp, filter::Criteria, palette, row};
use crate::{
    app::Fleetop,
    model::{Occupancy, Vendor},
};
use gpui_kit::{
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
    },
    prelude::*,
    *,
};

pub(crate) struct FilterPanel {
    pub open: bool,
    pub criteria: Criteria,
    model: Entity<InputState>,
    user: Entity<InputState>,
}

impl FilterPanel {
    pub(crate) fn new(
        open: bool,
        criteria: Criteria,
        window: &mut Window,
        cx: &mut Context<Fleetop>,
    ) -> Self {
        let mut field = |placeholder: &'static str, model: bool, value: Option<String>| {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value.unwrap_or_default())
            });
            cx.subscribe(&input, move |app, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let value = input.read(cx).value();
                    let value = (!value.trim().is_empty()).then(|| value.trim().to_owned());
                    let devices = &mut app.filters.criteria.devices;
                    if model {
                        devices.model = value;
                    } else {
                        if value.is_some() {
                            devices.mine = false;
                        }
                        devices.user = value;
                    }
                    app.overlays.cards_rebuilt();
                    cx.notify();
                }
            })
            .detach();
            input
        };
        Self {
            open,
            model: field("Model contains…", true, criteria.devices.model.clone()),
            user: field("Exact user…", false, criteria.devices.user.clone()),
            criteria,
        }
    }
}

impl Criteria {
    fn description(&self) -> String {
        let mut parts = self.scope.groups.clone();
        if self.scope.pinned {
            parts.push("Pinned".into());
        }
        let f = &self.devices;
        if let Some(v) = f.vendor {
            parts.push(v.label().into());
        }
        if let Some(model) = &f.model {
            parts.push(format!("Model: {model}"));
        }
        if let Some(user) = &f.user {
            parts.push(format!("User: {user}"));
        }
        if let Some(state) = f.state {
            parts.push(format!("{state:?}"));
        }
        if f.mine {
            parts.push("Mine".into());
        }
        parts.join(" · ")
    }
}

fn chip(id: impl Into<ElementId>, label: impl Into<SharedString>, active: bool) -> Button {
    Button::new(id)
        .xsmall()
        .label(label)
        .when(active, |b| b.primary())
}

impl Fleetop {
    pub(super) fn filter_heading(&self, cx: &Context<Self>) -> Div {
        let panel = &self.filters;
        let active = panel.criteria.active();
        row()
            .gap(dp(6.))
            .flex_1()
            .min_w_0()
            .child(
                chip(
                    "filters",
                    if panel.open { "Done" } else { "Filters" },
                    active || panel.open,
                )
                .on_click(cx.listener(|app, _, window, cx| {
                    app.filters.open = !app.filters.open;
                    window.blur(cx);
                    cx.notify();
                })),
            )
            .when(active, |r| {
                r.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(panel.criteria.description()),
                )
                .child(
                    Button::new("reset-filters")
                        .xsmall()
                        .ghost()
                        .label("Reset")
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.filters.criteria = Criteria::default();
                            for input in [&app.filters.model, &app.filters.user] {
                                input.update(cx, |input, cx| input.set_value("", window, cx));
                            }
                            app.overlays.cards_rebuilt();
                            cx.notify();
                        })),
                )
            })
    }

    pub(super) fn filter_panel(&self, cx: &Context<Self>) -> Div {
        let panel = &self.filters;
        let scope = &panel.criteria.scope;
        let devices = &panel.criteria.devices;
        let p = palette(cx);
        let line = || row().flex_wrap().gap(dp(6.));
        div()
            .flex()
            .flex_col()
            .gap(dp(8.))
            .mb(dp(8.))
            .p(dp(10.))
            .rounded(dp(10.))
            .bg(rgb(p.raised))
            .text_size(dp(12.))
            .child(
                line()
                    .child(
                        div()
                            .w(dp(155.))
                            .child(Input::new(&panel.model).small().cleanable(true)),
                    )
                    .child(
                        div()
                            .w(dp(145.))
                            .child(Input::new(&panel.user).small().cleanable(true)),
                    )
                    .child(chip("mine", "Mine", devices.mine).on_click(cx.listener(
                        |app, _, window, cx| {
                            let f = &mut app.filters.criteria.devices;
                            f.mine = !f.mine;
                            f.user = None;
                            app.filters
                                .user
                                .update(cx, |input, cx| input.set_value("", window, cx));
                            app.overlays.cards_rebuilt();
                            cx.notify();
                        },
                    )))
                    .children(
                        [Vendor::Nvidia, Vendor::Amd, Vendor::Ascend, Vendor::Tpu].map(|vendor| {
                            let active = devices.vendor == Some(vendor);
                            chip(vendor.label(), vendor.label(), active).on_click(cx.listener(
                                move |app, _, _, cx| {
                                    app.filters.criteria.devices.vendor =
                                        (!active).then_some(vendor);
                                    app.overlays.cards_rebuilt();
                                    cx.notify();
                                },
                            ))
                        }),
                    )
                    .children([Occupancy::Free, Occupancy::Taken, Occupancy::Unknown].map(
                        |state| {
                            let active = devices.state == Some(state);
                            chip(
                                SharedString::from(format!("state-{state:?}")),
                                format!("{state:?}"),
                                active,
                            )
                            .on_click(cx.listener(
                                move |app, _, _, cx| {
                                    app.filters.criteria.devices.state = (!active).then_some(state);
                                    app.overlays.cards_rebuilt();
                                    cx.notify();
                                },
                            ))
                        },
                    )),
            )
            .child(
                line()
                    .child(chip("pinned", "Pinned", scope.pinned).on_click(cx.listener(
                        |app, _, _, cx| {
                            let scope = &mut app.filters.criteria.scope;
                            scope.pinned = !scope.pinned;
                            app.overlays.cards_rebuilt();
                            cx.notify();
                        },
                    )))
                    .child(
                        div()
                            .ml(dp(6.))
                            .text_color(rgb(p.muted))
                            .child("Original group"),
                    )
                    .children(self.layout.groups().enumerate().map(|(index, group)| {
                        let group = group.to_owned();
                        chip(
                            ("filter-group", index),
                            group.clone(),
                            scope.groups.contains(&group),
                        )
                        .on_click(cx.listener(move |app, _, _, cx| {
                            let groups = &mut app.filters.criteria.scope.groups;
                            if groups.contains(&group) {
                                groups.retain(|g| g != &group);
                            } else {
                                groups.push(group.clone());
                            }
                            app.overlays.cards_rebuilt();
                            cx.notify();
                        }))
                    })),
            )
    }
}
