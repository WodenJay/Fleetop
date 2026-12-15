use crate::{
    app::Fleetop,
    settings::{PINNED, UNREACHABLE},
    ui::{Colors, palette},
};
use gpui_kit::{
    component::{
        Icon, IconName, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        input::{Input, InputState},
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
    },
    prelude::*,
    *,
};

struct DragHost(String);

impl Render for DragHost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .p_2()
            .bg(rgb(palette(cx).panel))
            .text_color(rgb(palette(cx).text))
            .child(self.0.clone())
    }
}

pub(super) fn grip(alias: &str, p: Colors) -> impl IntoElement {
    div()
        .id("grip")
        .cursor_grab()
        .text_color(rgb(p.muted))
        .py(px(8.))
        .child(Icon::new(assets::IconName::GripVertical).size(px(14.)))
        .on_click(|_, _, cx| cx.stop_propagation())
        .on_drag(DragHost(alias.to_owned()), |host, _, _, cx| {
            cx.new(|_| DragHost(host.0.clone()))
        })
}

pub(super) fn drop_target<E: InteractiveElement>(
    element: E,
    group: &str,
    target: Option<String>,
    cx: &Context<Fleetop>,
) -> E {
    if group == UNREACHABLE {
        return element;
    }
    let group = group.to_owned();
    element
        .drag_over::<DragHost>(|style, _, _, cx| {
            style
                .bg(rgb(palette(cx).highlight))
                .border_color(rgb(palette(cx).mine))
        })
        .on_drop(cx.listener(move |app, host: &DragHost, _, cx| {
            app.edit_layout(
                |layout| layout.place(&host.0, &group, target.as_deref()),
                cx,
            );
        }))
}

pub(super) fn overflow(alias: &str, cx: &Context<Fleetop>) -> impl IntoElement {
    div()
        .id("overflow")
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(
            Button::new("host-actions")
                .icon(IconName::Ellipsis)
                .xsmall()
                .ghost()
                .dropdown_menu(menu(alias, cx))
                .anchor(Anchor::TopRight),
        )
}

pub(super) fn menu(
    alias: &str,
    cx: &Context<Fleetop>,
) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
    let view = cx.entity().downgrade();
    let alias = alias.to_owned();
    move |mut menu, _, cx| {
        let Some(entity) = view.upgrade() else {
            return menu;
        };
        let layout = &entity.read(cx).layout;
        let pinned = layout.pinned(&alias);
        let action = |label: &str, change: Change| {
            let view = view.clone();
            let alias = alias.clone();
            PopupMenuItem::new(label.to_owned()).on_click(move |_, window, cx| {
                let _ = view.update(cx, |app, cx| change.apply(app, &alias, window, cx));
            })
        };
        menu = menu
            .scrollable(true)
            .item(action(
                if pinned { "Unpin" } else { "Pin to top" },
                Change::Pin,
            ))
            .item(action("Rename…", Change::Rename))
            .separator()
            .label("Move to");
        for group in layout.groups() {
            menu = menu.item(action(group, Change::Move(group.into())));
        }
        menu.item(action("New group…", Change::NewGroup))
    }
}

enum Change {
    Pin,
    Move(String),
    Rename,
    NewGroup,
}

impl Change {
    fn apply(
        &self,
        app: &mut Fleetop,
        alias: &str,
        window: &mut Window,
        cx: &mut Context<Fleetop>,
    ) {
        match self {
            Self::Pin => app.edit_layout(
                |layout| {
                    if layout.pinned(alias) {
                        layout.unpin(alias)
                    } else {
                        layout.place(alias, PINNED, None)
                    }
                },
                cx,
            ),
            Self::Move(group) => app.edit_layout(|layout| layout.place(alias, group, None), cx),
            Self::Rename => prompt(alias, Some(app.layout.display_name(alias)), window, cx),
            Self::NewGroup => prompt(alias, None, window, cx),
        }
    }
}

fn prompt(alias: &str, current: Option<&str>, window: &mut Window, cx: &mut Context<Fleetop>) {
    let alias = alias.to_owned();
    let rename = current.is_some();
    let input = cx.new(|cx| {
        InputState::new(window, cx).default_value(current.unwrap_or_default().to_owned())
    });
    let view = cx.entity().downgrade();
    window.open_alert_dialog(cx, move |dialog, _, _| {
        let alias = alias.clone();
        let view = view.clone();
        let input = input.clone();
        dialog
            .title(if rename { "Rename host" } else { "New group" })
            .description(if rename {
                format!("Leave empty to use {alias}.")
            } else {
                format!("Move {alias} into this group. Pinned and Unreachable are reserved.")
            })
            .child(Input::new(&input))
            .show_cancel(true)
            .ok_text(if rename { "Save" } else { "Create" })
            .on_ok(move |_, _, cx| {
                let text = input.read(cx).value();
                let name = text.trim();
                if !rename && matches!(name, "" | PINNED | UNREACHABLE) {
                    return false;
                }
                let _ = view.update(cx, |app, cx| {
                    app.edit_layout(
                        |layout| {
                            if rename {
                                layout.rename(&alias, name)
                            } else {
                                layout.place(&alias, name, None)
                            }
                        },
                        cx,
                    )
                });
                true
            })
    });
}
