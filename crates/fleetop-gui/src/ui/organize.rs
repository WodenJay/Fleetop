use crate::{app::Fleetop, settings::PINNED, ssh::terminal, ui::dp};
use fleetop_core::daemon::AlertTarget;
use gpui_kit::{
    component::{
        Icon, IconName, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        dialog::AlertDialog,
        input::{Input, InputState},
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        notification::Notification,
    },
    prelude::*,
    *,
};
use serde::{Deserialize, Serialize};
use std::rc::Rc;

#[derive(Clone, Serialize, Deserialize)]
pub(crate) enum DialogDraft<T = String> {
    Alert(AlertTarget, [T; 4]),
    Prompt(Prompt, T),
}

impl<T> DialogDraft<T> {
    fn capture(&self, value: impl Fn(&T) -> String) -> DialogDraft {
        match self {
            Self::Prompt(action, input) => DialogDraft::Prompt(action.clone(), value(input)),
            Self::Alert(targets, fields) => {
                DialogDraft::Alert(targets.clone(), fields.each_ref().map(value))
            }
        }
    }
}

impl Fleetop {
    pub(crate) fn dialog_draft(&self, cx: &App) -> Option<DialogDraft> {
        Some(
            self.dialog
                .upgrade()?
                .capture(|input| input.read(cx).value().to_string()),
        )
    }
}

impl DialogDraft {
    pub(crate) fn restore(self, app: &mut Fleetop, window: &mut Window, cx: &mut Context<Fleetop>) {
        let live = Rc::new(match self {
            Self::Prompt(action, text) => DialogDraft::Prompt(
                action,
                cx.new(|cx| InputState::new(window, cx).default_value(text)),
            ),
            Self::Alert(targets, mut values) => DialogDraft::Alert(
                targets,
                std::array::from_fn(|i| {
                    cx.new(|cx| {
                        InputState::new(window, cx)
                            .placeholder(ALERT_FIELDS[i].1)
                            .default_value(std::mem::take(&mut values[i]))
                    })
                }),
            ),
        });
        app.dialog = Rc::downgrade(&live);
        let view = cx.weak_entity();
        // At startup the window root is installed after Fleetop is constructed.
        window.defer(cx, move |window, cx| {
            window.open_alert_dialog(cx, move |dialog, _, _| match live.as_ref() {
                DialogDraft::Alert(targets, fields) => alert_dialog(dialog, targets, fields),
                DialogDraft::Prompt(action, input) => {
                    prompt_dialog(dialog, action, input, view.clone())
                }
            });
        });
    }
}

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
        let selection = &entity.read(cx).selection;
        let custom = if selection.len() > 1 && selection.contains(&alias) {
            "Custom alert for selection…"
        } else {
            "Custom availability alert…"
        };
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
            .item(action(custom, Change::CustomAlert))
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
    CustomAlert,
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
                    super::copy(cx, command);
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
            Self::CustomAlert => {
                let targets = if app.selection.contains(alias) {
                    app.selection.targets()
                } else {
                    vec![alias.to_owned()]
                };
                custom_alert(app, AlertTarget::Fixed(targets), window, cx);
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
            Self::Move(group) => {
                group_edit(app, window, cx, |org| {
                    org.move_to_group(group, &[alias.into()])
                });
            }
            Self::Rename => Prompt::Host(alias.into()).open(app, window, cx),
            Self::Note => app.edit_note(alias, window, cx),
            Self::ClearNote => app.clear_note(alias, cx),
            Self::NewGroup => Prompt::Create(Some(alias.into())).open(app, window, cx),
        }
    }
}

pub(super) fn custom_alert(
    app: &mut Fleetop,
    targets: AlertTarget,
    window: &mut Window,
    cx: &mut Context<Fleetop>,
) {
    DialogDraft::Alert(targets, Default::default()).restore(app, window, cx);
}

const ALERT_FIELDS: [(&str, &str); 4] = [
    ("Vendor", "nvidia, amd, ascend or tpu"),
    ("Model contains", "e.g. H100"),
    ("Minimum free devices from one vendor", "1"),
    (
        "Minimum memory remaining per device",
        "e.g. 64GiB or 65536MiB",
    ),
];

fn alert_dialog(
    dialog: AlertDialog,
    targets: &AlertTarget,
    fields: &[Entity<InputState>; 4],
) -> AlertDialog {
    use fleetop_core::{
        daemon::{Client, Condition},
        filter::{Filter, memory_mib, vendor},
    };
    let label = match targets {
        AlertTarget::Fixed(aliases) if aliases.len() > 1 => {
            format!("{} selected hosts", aliases.len())
        }
        _ => targets.label(),
    };
    let targets = targets.clone();
    let inputs = fields.clone();
    dialog
        .title(format!("Availability alert · {label}"))
        .description("Leave any field blank to skip that condition.")
        .children(ALERT_FIELDS.iter().zip(fields).map(|((label, _), input)| {
            div()
                .flex()
                .flex_col()
                .gap(dp(4.))
                .child(*label)
                .child(Input::new(input))
        }))
        .show_cancel(true)
        .ok_text("Create alert")
        .on_ok(move |_, window, cx| {
            let [v, model, count, memory] = inputs
                .each_ref()
                .map(|input| input.read(cx).value().trim().to_owned());
            let submit = || -> Result<(), String> {
                let filter = Filter {
                    vendor: if v.is_empty() {
                        None
                    } else {
                        Some(
                            vendor(&v.to_ascii_lowercase())
                                .ok_or("Choose nvidia, amd, ascend or tpu.")?,
                        )
                    },
                    model: (!model.is_empty()).then_some(model.clone()),
                    min_count: if count.is_empty() {
                        None
                    } else {
                        Some(
                            count
                                .parse()
                                .map_err(|_| "Enter a positive device count.")?,
                        )
                    },
                    min_memory_mib: if memory.is_empty() {
                        None
                    } else {
                        Some(
                            memory_mib(&memory)
                                .ok_or("Enter a positive whole number with MiB or GiB.")?,
                        )
                    },
                    ..Default::default()
                };
                Client::connect()
                    .map_err(|e| e.to_string())?
                    .ok_or("Fleetop is disconnected.")?
                    .add_alert(targets.clone(), Condition::from_filter(filter))
                    .map_err(|e| e.to_string())?;
                Ok(())
            };
            if let Err(error) = submit() {
                window.push_notification(Notification::error(error), cx);
                return false;
            }
            true
        })
}

fn group_edit(
    app: &mut Fleetop,
    window: &mut Window,
    cx: &mut Context<Fleetop>,
    edit: impl FnOnce(&mut fleetop_core::settings::Organization) -> Result<(), String>,
) -> bool {
    let mut next = (*app.layout).clone();
    if let Err(message) = edit(&mut next) {
        window.push_notification(Notification::error(message), cx);
        return false;
    }
    app.edit_layout(|layout| **layout = next, cx);
    app.layout.error.is_none()
}

pub(super) fn group_menu(name: &str, cx: &Context<Fleetop>) -> impl IntoElement + use<> {
    let view = cx.weak_entity();
    let name = name.to_owned();
    Button::new("group-actions")
        .xsmall()
        .ghost()
        .icon(IconName::Ellipsis)
        .tooltip("Group actions")
        .dropdown_menu(move |menu, _, _| {
            let item = |label: &'static str, action: Prompt| {
                let view = view.clone();
                PopupMenuItem::new(label).on_click(move |_, window, cx| {
                    let _ = view.update(cx, |app, cx| action.clone().open(app, window, cx));
                })
            };
            if name == "Hosts" {
                menu.item(item("New group…", Prompt::Create(None)))
            } else {
                menu.item(item("Rename group…", Prompt::Rename(name.clone())))
                    .item(item("Remove group…", Prompt::Remove(name.clone())))
            }
        })
        .anchor(Anchor::TopRight)
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) enum Prompt {
    Host(String),
    Create(Option<String>),
    Rename(String),
    Remove(String),
}

impl Prompt {
    fn open(self, app: &mut Fleetop, window: &mut Window, cx: &mut Context<Fleetop>) {
        let current = match &self {
            Self::Host(alias) => app.layout.display_name(alias).into(),
            Self::Rename(group) => group.clone(),
            Self::Create(_) | Self::Remove(_) => String::new(),
        };
        DialogDraft::Prompt(self, current).restore(app, window, cx);
    }
}

fn prompt_dialog(
    dialog: AlertDialog,
    action: &Prompt,
    input: &Entity<InputState>,
    view: WeakEntity<Fleetop>,
) -> AlertDialog {
    let (title, description, ok) = match action {
        Prompt::Host(alias) => (
            "Rename host",
            format!("Leave empty to use {alias}."),
            "Save",
        ),
        Prompt::Create(alias) => (
            "New group",
            alias.as_ref().map_or_else(
                || "Choose a unique group name.".into(),
                |a| format!("Move {a} into this group."),
            ),
            "Create",
        ),
        Prompt::Rename(group) => (
            "Rename group",
            format!("Choose a new name for {group}."),
            "Save",
        ),
        Prompt::Remove(group) => (
            "Remove group?",
            format!(
                "Move all members of {group} to Hosts, keep their settings and cancel alerts for this group."
            ),
            "Remove",
        ),
    };
    let action = action.clone();
    let input = input.clone();
    dialog
        .title(title)
        .description(description)
        .when(!matches!(action, Prompt::Remove(_)), |dialog| {
            dialog.child(Input::new(&input))
        })
        .show_cancel(true)
        .ok_text(ok)
        .on_ok(move |_, window, cx| {
            let text = input.read(cx).value();
            let name = text.as_ref();
            view.update(cx, |app, cx| {
                if let Prompt::Host(alias) = &action {
                    app.edit_preferences(|layout| layout.rename(alias, name), cx);
                    return app.layout.error.is_none();
                }
                group_edit(app, window, cx, |org| match &action {
                    Prompt::Create(Some(alias)) => org.new_group_for(alias, name),
                    Prompt::Create(None) => org.create_group(name),
                    Prompt::Rename(group) => org
                        .rename_group(group, name)
                        .map_err(|errors| errors.join("\n")),
                    Prompt::Remove(group) => org.remove_group(group),
                    Prompt::Host(..) => unreachable!(),
                })
            })
            .unwrap_or(false)
        })
}

#[cfg(test)]
mod tests {
    use super::{AlertTarget, DialogDraft, Prompt};

    #[test]
    fn update_keeps_original_rename_target_when_the_input_was_cleared() {
        let draft = DialogDraft::Prompt(Prompt::Rename("Lab".into()), "");
        let DialogDraft::Prompt(Prompt::Rename(group), text) =
            draft.capture(|value| value.to_string())
        else {
            panic!("expected a rename prompt");
        };
        assert_eq!(group, "Lab");
        assert_eq!(text, "");
    }

    #[test]
    fn update_keeps_unsubmitted_alert_fields_and_original_selection() {
        let draft = DialogDraft::Alert(
            AlertTarget::Fixed(vec!["one".into(), "two".into()]),
            [" amd ", "", "0", "16Gi"],
        );
        let saved = serde_json::to_vec(&draft.capture(|value| value.to_string())).unwrap();
        let DialogDraft::Alert(AlertTarget::Fixed(targets), fields) =
            serde_json::from_slice::<DialogDraft>(&saved).unwrap()
        else {
            panic!("expected a selection alert");
        };
        assert_eq!(targets, ["one", "two"]);
        assert_eq!(fields, [" amd ", "", "0", "16Gi"]);
    }
}
