use crate::{
    app::Fleetop,
    settings::{PINNED, UNREACHABLE},
    ssh::terminal,
    ui::dp,
};
use gpui_kit::{
    component::{
        Icon, IconName, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        input::{Input, InputState},
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        notification::Notification,
    },
    prelude::*,
    *,
};

pub(super) fn alert_bell(app: &Fleetop, alias: &str) -> Option<Icon> {
    app.sessions
        .alert_armed(alias)
        .then(|| Icon::new(assets::IconName::Bell).size(dp(13.)))
}

pub(super) fn actions(
    app: &Fleetop,
    alias: &str,
    in_detail: bool,
    cx: &Context<Fleetop>,
) -> Stateful<Div> {
    let view = cx.weak_entity();
    let host = alias.to_owned();
    let action = |label: &'static str, icon: assets::IconName, change: Change| {
        let alias = alias.to_owned();
        let button = Button::new(label)
            .icon(Icon::new(icon).size(dp(14.)))
            .on_click(cx.listener(move |app, _, window, cx| {
                cx.stop_propagation();
                change.apply(app, &alias, window, cx);
            }));
        if in_detail {
            button.small().label(label)
        } else {
            button.xsmall().ghost().tooltip(label)
        }
    };
    let hover_only = !in_detail
        && app.layout.mode == crate::settings::Mode::Overview
        && !app.overlays.holds_actions(alias);
    let hide_until_card_hover =
        |row: Div| row.invisible().group_hover("host-card", |s| s.visible());
    let gap = dp(if in_detail { 6. } else { 2. });
    let note = div()
        .when(
            hover_only && app.layout.note(alias).is_none(),
            hide_until_card_hover,
        )
        .child(super::notes::button(app, alias, in_detail, cx));
    let controls = super::row()
        .gap(gap)
        .when(hover_only, hide_until_card_hover)
        .when(in_detail, |row| {
            row.child(action(
                "Copy SSH command",
                assets::IconName::Copy,
                Change::Copy,
            ))
        })
        .child(action(
            "Open terminal",
            assets::IconName::Terminal,
            Change::Terminal,
        ))
        .child(
            Button::new("host-actions")
                .icon(IconName::Ellipsis)
                .xsmall()
                .ghost()
                .dropdown_menu(menu(alias, cx))
                .anchor(Anchor::TopRight)
                .on_open_change(move |open, _, cx| {
                    let _ = view.update(cx, |app, cx| {
                        app.overlays.set_menu(&host, *open);
                        cx.notify();
                    });
                }),
        );
    super::row()
        .id("ssh-actions")
        .flex_shrink_0()
        .gap(gap)
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(note)
        .child(controls)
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
        let armed = entity.read(cx).sessions.alert_armed(&alias);
        let qualified = entity
            .read(cx)
            .sessions
            .hosts()
            .any(|host| host.alias == alias && host.vendor_labels());
        if armed {
            let host = alias.clone();
            cx.observe(&entity, move |_, app, cx| {
                if !app.read(cx).sessions.alert_armed(&host) {
                    cx.emit(DismissEvent);
                }
            })
            .detach();
        }
        let layout = &entity.read(cx).layout;
        if layout.tile {
            let view = view.clone();
            menu = menu
                .item(
                    PopupMenuItem::new("Exit tile").on_click(move |_, window, cx| {
                        let _ = view.update(cx, |app, cx| app.toggle_tile(window, cx));
                    }),
                )
                .separator();
        }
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
            .item(action("Copy SSH command", Change::Copy))
            .item(action("Open terminal", Change::Terminal))
            .item(action(
                match (qualified, armed) {
                    (true, true) => "Cancel availability alert",
                    (true, false) => "Notify when a device frees",
                    (false, true) => "Cancel GPU alert",
                    (false, false) => "Notify when a GPU frees",
                },
                Change::Alert(!armed),
            ))
            .separator()
            .item(action(
                if pinned { "Unpin" } else { "Pin to top" },
                Change::Pin,
            ))
            .item(action("Rename…", Change::Rename))
            .map(|menu| {
                if layout.note(&alias).is_some() {
                    menu.item(action("Edit note…", Change::Note))
                        .item(action("Clear note", Change::ClearNote))
                } else {
                    menu.item(action("Add note…", Change::Note))
                }
            })
            .separator()
            .label("Move to");
        for group in layout.groups() {
            menu = menu.item(action(group, Change::Move(group.into())));
        }
        menu.item(action("New group…", Change::NewGroup))
            .separator()
            .item(action("Hide host", Change::Hide))
    }
}

enum Change {
    Copy,
    Terminal,
    Alert(bool),
    Hide,
    Pin,
    Move(String),
    Rename,
    Note,
    ClearNote,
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
            Self::Copy => match terminal::clipboard(alias) {
                Ok(command) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(command));
                    window.push_notification(Notification::success("SSH command copied"), cx);
                }
                Err(e) => window.push_notification(Notification::error(e.to_string()), cx),
            },
            #[cfg(windows)]
            Self::Terminal => {
                let alias = alias.to_owned();
                let template = app.layout.terminal.active_template().map(str::to_owned);
                let handle = window.window_handle();
                cx.spawn(async move |_, cx| {
                    let result = cx
                        .background_spawn(
                            async move { terminal::open(&alias, template.as_deref()) },
                        )
                        .await;
                    if let Err(e) = result {
                        let _ = handle.update(cx, |_, window, cx| {
                            window.push_notification(
                                Notification::error(terminal::open_error(e)),
                                cx,
                            );
                        });
                    }
                })
                .detach();
            }
            #[cfg(unix)]
            Self::Terminal => {
                if let Err(e) = terminal::open(alias, app.layout.terminal.active_template()) {
                    window.push_notification(Notification::error(terminal::open_error(e)), cx);
                }
            }
            Self::Alert(armed) => {
                let result = fleetop_core::daemon::Client::connect().and_then(|client| {
                    client
                        .ok_or_else(|| std::io::Error::other("Fleetop is disconnected."))?
                        .set_alert(alias, *armed)
                });
                if let Err(error) = result {
                    window.push_notification(Notification::error(error.to_string()), cx);
                }
            }
            Self::Hide => {
                app.edit_layout(
                    |layout| {
                        layout.hidden.insert(alias.into());
                    },
                    cx,
                );
                if !app.layout.hidden.contains(alias) {
                    return;
                }
                let message = format!("Hidden {} · Undo", app.layout.display_name(alias));
                let view = cx.entity().downgrade();
                let alias = alias.to_owned();
                window.push_notification(
                    Notification::info(message).on_click(move |_, _, cx| {
                        let _ = view.update(cx, |app, cx| app.restore(&alias, cx));
                    }),
                    cx,
                );
            }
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
            Self::Note => app.edit_note(alias, window, cx),
            Self::ClearNote => app.save_note(alias, "", cx),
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
                    if rename {
                        app.edit_preferences(|layout| layout.rename(&alias, name), cx);
                    } else {
                        app.edit_layout(|layout| layout.place(&alias, name, None), cx);
                    }
                });
                true
            })
    });
}
