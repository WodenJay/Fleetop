use fleetop_core::{
    daemon::{AlertTarget, Client, Condition, Outcome},
    filter::Filter,
    settings::{GroupScope, PINNED},
};
use std::io;
use time::OffsetDateTime;

#[derive(Clone)]
pub(super) enum Action {
    Pin,
    Unpin,
    Hide,
    Unhide,
    Rename,
    Note,
    CreateGroup,
    RenameGroup,
    RemoveGroup,
    Move,
    Reconnect,
    Ignore(u32),
    Unignore(String),
    AddAlert,
    RemoveAlert(String),
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

fn split(input: &str) -> io::Result<Vec<String>> {
    shlex::split(input).ok_or_else(|| invalid("Finish the quoted argument."))
}

fn group_names(input: &str) -> io::Result<[String; 2]> {
    let names = split(input)?;
    if names
        .iter()
        .any(|name| name.trim().is_empty() || name.starts_with('-'))
    {
        return Err(invalid("Invalid group name."));
    }
    names
        .try_into()
        .map_err(|_| invalid("Specify the current and new group names."))
}

fn selection(aliases: &[String]) -> io::Result<()> {
    if aliases.is_empty()
        || aliases
            .iter()
            .any(|a| a.trim().is_empty() || a.starts_with('-') || a.contains('\0'))
    {
        return Err(invalid("Select valid SSH aliases."));
    }
    Ok(())
}

fn alert(aliases: &[String], flags: Vec<String>) -> io::Result<(AlertTarget, Condition)> {
    let mut scope = GroupScope::default();
    let mut filter = Filter::default();
    let mut errors = vec![];
    let mut args = flags.into_iter().peekable();
    while let Some(flag) = args.next() {
        if !crate::filters::flag(
            "alert add",
            &flag,
            &mut args,
            &mut scope,
            &mut filter,
            &mut errors,
        ) {
            return Err(invalid(format!("Unexpected argument: {flag}")));
        }
        if let Some(error) = errors.pop() {
            return Err(invalid(error.message));
        }
    }
    let target = match scope.groups.as_slice() {
        [] => {
            selection(aliases)?;
            AlertTarget::Fixed(aliases.to_vec())
        }
        [group] => AlertTarget::Group(group.clone()),
        _ => return Err(invalid("Choose only one --group.")),
    };
    Ok((target, Condition::from_filter(filter)))
}

fn check_inventory(aliases: &[String], inventory: &[String]) -> io::Result<()> {
    if let Some(alias) = aliases.iter().find(|alias| !inventory.contains(alias)) {
        return Err(invalid(format!("Unknown SSH alias: {alias}")));
    }
    Ok(())
}

impl Action {
    fn validate(&self, aliases: &[String], input: &str) -> io::Result<()> {
        if input.contains('\0') {
            return Err(invalid("Unexpected null character."));
        }
        match self {
            Self::Rename if input.starts_with('-') => {
                return Err(invalid("Names cannot start with a dash."));
            }
            Self::Move | Self::CreateGroup | Self::RemoveGroup
                if input.trim().is_empty() || input.starts_with('-') =>
            {
                return Err(invalid("Specify a valid group name."));
            }
            Self::AddAlert | Self::CreateGroup | Self::RemoveGroup | Self::RenameGroup => {
                return Ok(());
            }
            Self::Move | Self::Rename | Self::Note => (),
            _ if !input.is_empty() => return Err(invalid("Unexpected input.")),
            Self::Ignore(0) => return Err(invalid("Specify a positive PID.")),
            Self::Unignore(id) | Self::RemoveAlert(id)
                if id.trim().is_empty() || id.starts_with('-') || id.contains('\0') =>
            {
                return Err(invalid("Specify a valid ID."));
            }
            Self::RemoveAlert(_) => return Ok(()),
            _ => (),
        }
        if matches!(
            self,
            Self::Rename | Self::Note | Self::Ignore(_) | Self::Unignore(_)
        ) && aliases.len() != 1
        {
            return Err(invalid("Select exactly one SSH alias."));
        }
        selection(aliases)
    }

    pub(super) fn command(&self, aliases: &[String], input: &str) -> String {
        self.preview(aliases, input)
            .unwrap_or_else(|error| error.to_string())
    }

    pub(super) fn preview(&self, aliases: &[String], input: &str) -> io::Result<String> {
        self.validate(aliases, input)?;
        let mut words = vec!["fleetop"];
        let pid;
        let args;
        let names;
        match self {
            Self::Note => {
                let alias = aliases[0].as_str();
                if input.is_empty() {
                    words.extend(["note", "clear", alias]);
                } else {
                    words.extend(["note", "set", alias]);
                    if input.starts_with('-') {
                        words.push("--");
                    }
                    words.push(input);
                }
            }
            Self::Rename => words.extend([
                "rename",
                &aliases[0],
                if input.is_empty() { "--clear" } else { input },
            ]),
            Self::Ignore(value) => {
                pid = value.to_string();
                words.extend(["ignore", &aliases[0], &pid]);
            }
            Self::Unignore(id) => words.extend(["unignore", &aliases[0], id]),
            Self::Move => words.extend(["group", "move", input]),
            Self::CreateGroup => words.extend(["group", "create", input]),
            Self::RemoveGroup => words.extend(["group", "remove", input]),
            Self::RenameGroup => {
                names = group_names(input)?;
                words.extend(["group", "rename", &names[0], &names[1]]);
            }
            Self::RemoveAlert(id) => words.extend(["alert", "remove", id]),
            Self::Pin => words.push("pin"),
            Self::Unpin => words.push("unpin"),
            Self::Hide => words.push("hide"),
            Self::Unhide => words.push("unhide"),
            Self::Reconnect => words.push("reconnect"),
            Self::AddAlert => {
                args = split(input)?;
                let (target, _) = alert(aliases, args.clone())?;
                words.extend(["alert", "add"]);
                if matches!(target, AlertTarget::Fixed(_)) {
                    words.extend(aliases.iter().map(String::as_str));
                }
                words.extend(args.iter().map(String::as_str));
            }
        }
        if matches!(
            self,
            Self::Pin | Self::Unpin | Self::Hide | Self::Unhide | Self::Reconnect | Self::Move
        ) {
            words.extend(aliases.iter().map(String::as_str));
        }
        shlex::try_join(words).map_err(|e| invalid(e.to_string()))
    }

    pub(super) fn apply(&self, aliases: &[String], input: &str) -> io::Result<String> {
        self.validate(aliases, input)?;
        match self {
            Self::RemoveAlert(id) => {
                Client::remove_alert(id)?;
                Ok(format!("Removed alert {id}."))
            }
            Self::CreateGroup => {
                Client::edit(|_, settings| {
                    settings.organization.create_group(input).map_err(invalid)
                })?;
                Ok(format!("Created group {input}."))
            }
            Self::RemoveGroup => {
                Client::edit(|_, settings| {
                    settings.organization.remove_group(input).map_err(invalid)
                })?;
                Ok(format!("Removed group {input}."))
            }
            Self::RenameGroup => {
                let [old, new] = group_names(input)?;
                Client::edit(|_, settings| {
                    settings
                        .organization
                        .rename_group(&old, &new)
                        .map_err(|messages| invalid(messages.join("; ")))
                })?;
                Ok(format!("Renamed {old} to {new}."))
            }
            Self::Reconnect => {
                let (inventory, org) = Client::inventory()?;
                check_inventory(aliases, &inventory)?;
                if let Some(alias) = aliases.iter().find(|a| org.hidden.contains(*a)) {
                    return Err(invalid(format!("Unhide {alias} first.")));
                }
                let rows = Client::start()?.reconnect_and_wait(aliases.to_vec())?;
                let errors: Vec<_> = rows
                    .iter()
                    .filter_map(|r| r.error.as_ref().map(|e| format!("{}: {e}", r.alias)))
                    .collect();
                if !errors.is_empty() {
                    return Err(io::Error::other(errors.join("; ")));
                }
                let count = rows
                    .iter()
                    .filter(|r| r.outcome == Outcome::Recovered)
                    .count();
                Ok(format!(
                    "Reconnected {count} of {} selected.",
                    aliases.len()
                ))
            }
            Self::Ignore(pid) => {
                check_inventory(aliases, &Client::inventory()?.0)?;
                Client::ignore(aliases[0].clone(), *pid)?;
                Ok("Command ignored.".into())
            }
            Self::Unignore(id) => {
                check_inventory(aliases, &Client::inventory()?.0)?;
                Client::unignore(aliases[0].clone(), id.clone())?;
                Ok("Rule removed.".into())
            }
            Self::AddAlert => {
                let (target, condition) = alert(aliases, split(input)?)?;
                let alert = Client::start()?
                    .add_alert(target, condition)?
                    .ok_or_else(|| io::Error::other("Missing alert record."))?;
                Ok(format!(
                    "Waiting for {}: {}.",
                    alert.targets.label(),
                    alert.condition.label()
                ))
            }
            _ => {
                Client::edit(|inventory, settings| {
                    check_inventory(aliases, inventory)?;
                    let org = &mut settings.organization;
                    if matches!(self, Self::Move) {
                        return org.move_to_group(input, aliases).map_err(invalid);
                    }
                    for alias in aliases {
                        match self {
                            Self::Pin if !org.pinned(alias) => org.place(alias, PINNED, None),
                            Self::Unpin => org.unpin(alias),
                            Self::Hide => {
                                org.hidden.insert(alias.clone());
                            }
                            Self::Unhide => {
                                org.hidden.remove(alias);
                            }
                            Self::Rename => org.rename(alias, input),
                            Self::Note => org.set_note(
                                alias,
                                input,
                                OffsetDateTime::now_utc().unix_timestamp(),
                            ),
                            _ => (),
                        }
                    }
                    Ok(())
                })?;
                Ok(format!("Saved settings for {}.", aliases.join(", ")))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Action;

    #[test]
    fn empty_or_ambiguous_selection_never_broadens_the_action() {
        for action in [Action::Reconnect, Action::AddAlert, Action::Pin] {
            assert!(!action.command(&[], "").starts_with("fleetop "));
            assert_eq!(
                action.apply(&[], "").unwrap_err().kind(),
                std::io::ErrorKind::InvalidInput
            );
        }
        let aliases = ["train".into(), "eval".into()];
        assert!(Action::Rename.apply(&aliases, "test").is_err());
        assert!(Action::Ignore(123).apply(&aliases, "").is_err());
    }

    #[test]
    fn alert_filters_cannot_inject_or_expand_targets() {
        let aliases = ["train".into(), "eval".into()];
        assert_eq!(
            Action::AddAlert.command(&aliases, ""),
            "fleetop alert add train eval"
        );
        let flags = "--group 'Lab A' --model 'A 100' --min-count 2";
        assert_eq!(
            shlex::split(&Action::AddAlert.command(&aliases, flags)).unwrap(),
            [
                "fleetop",
                "alert",
                "add",
                "--group",
                "Lab A",
                "--model",
                "A 100",
                "--min-count",
                "2"
            ]
        );
        for input in [
            "another",
            "--group 'Lab",
            "--group A --group B",
            "--vendor bogus",
            "--min-count 0",
        ] {
            assert_eq!(
                Action::AddAlert.apply(&aliases, input).unwrap_err().kind(),
                std::io::ErrorKind::InvalidInput
            );
        }
    }

    #[test]
    fn group_names_are_raw_except_for_the_two_name_rename() {
        let aliases = ["train".into(), "eval".into()];
        assert_eq!(
            shlex::split(&Action::Move.command(&aliases, "Lab A")).unwrap(),
            ["fleetop", "group", "move", "Lab A", "train", "eval"]
        );
        assert_eq!(
            shlex::split(&Action::RenameGroup.command(&aliases, "'Lab A' 'Lab B'")).unwrap(),
            ["fleetop", "group", "rename", "Lab A", "Lab B"]
        );
        assert!(Action::RenameGroup.apply(&[], "Lab A B").is_err());
    }

    #[test]
    fn a_note_is_one_literal_argument() {
        let note = "--clear Bob's $HOME; next";
        let command = Action::Note.command(&["train".into()], note);
        assert_eq!(
            shlex::split(&command).unwrap(),
            ["fleetop", "note", "set", "train", "--", note]
        );
        assert_eq!(
            Action::Note.command(&["train".into()], ""),
            "fleetop note clear train"
        );
    }
}
