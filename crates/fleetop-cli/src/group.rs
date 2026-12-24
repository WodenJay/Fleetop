use crate::{
    Options,
    output::{self, Error},
};
use fleetop_core::{daemon::Client, settings::PINNED};
use std::{io, process::ExitCode};

pub fn run(mut options: Options, args: Vec<String>, mut errors: Vec<Error>) -> ExitCode {
    let mut words = vec![];
    for arg in args {
        if options.flag(&arg) {
            continue;
        }
        if arg.starts_with('-') {
            errors.push(Error::input(format!("Unknown option: {arg}")));
        } else {
            words.push(arg);
        }
    }
    let action = words.first().map_or("", String::as_str);
    let (usage, purpose, example) = match action {
        "list" => (
            "list",
            "List groups and SSH aliases, including hidden and unreachable members.",
            "list --json",
        ),
        "move" => (
            "move GROUP ALIAS...",
            "Move exact SSH aliases to an existing group, keeping pins. All must be valid.",
            "move Lab train eval",
        ),
        "rename" => (
            "rename GROUP NAME",
            "Rename an ordinary group, keeping its members and watches.",
            "rename Lab Training",
        ),
        "remove" => (
            "remove GROUP",
            "Remove an ordinary group and return its members to Hosts with settings intact.",
            "remove Lab",
        ),
        "create" => (
            "create NAME",
            "Create an empty group with a unique name.",
            "create Lab",
        ),
        "" => (
            "<COMMAND>",
            "Manage server groups.\n\nCommands:\n  list    List groups and members\n  create  Add an empty group\n  move    Move servers into a group\n  rename  Rename a group\n  remove  Return members to Hosts",
            "list",
        ),
        _ => {
            errors.push(Error::input(format!("Unknown group command: {action}")));
            return output::failure("group", options.json, 2, &errors);
        }
    };
    if errors.is_empty() && (options.help || action.is_empty()) {
        println!(
            "{purpose}

Usage: fleetop group {usage} [OPTIONS]

Options:
  --json      Print results as JSON
  --wide      Show complete table values
  --no-color  Disable terminal color
  -h, --help  Show this guide

Changes are shared without starting monitoring. Hosts is the default group.
Pinned and Unreachable are reserved sections. New names must be unique
ignoring case, with no outer whitespace, leading dash or control characters.{}

Examples:
  fleetop group {example}",
            if matches!(action, "remove" | "") {
                "\nRemoving a group cancels its waiting alerts."
            } else {
                ""
            }
        );
        return ExitCode::SUCCESS;
    }
    let command = &format!("group {action}");
    if !matches!(
        (action, words.len()),
        ("list", 1) | ("create" | "remove", 2) | ("move", 3..) | ("rename", 3)
    ) {
        errors.push(Error::input(format!("Use fleetop group {usage}.")));
    }
    if !errors.is_empty() && (action == "list" || words.len() < 2) {
        return output::failure(command, options.json, 2, &errors);
    }
    if action == "list" {
        let (aliases, mut org) = match Client::inventory() {
            Ok(value) => value,
            Err(e) => {
                return output::failure(
                    command,
                    options.json,
                    1,
                    &[Error {
                        code: "settings_read",
                        ..Error::input(e.to_string())
                    }],
                );
            }
        };
        org.register(aliases.iter().map(String::as_str));
        #[derive(serde::Serialize)]
        struct Row<'a> {
            name: &'a str,
            aliases: Vec<&'a str>,
        }
        let rows: Vec<_> = org
            .orders()
            .filter(|(name, _)| *name != PINNED)
            .map(|(name, order)| Row {
                name,
                aliases: order
                    .iter()
                    .filter(|a| aliases.contains(a))
                    .map(String::as_str)
                    .collect(),
            })
            .collect();
        if options.json {
            output::report(command, "success", rows, &[]);
        } else {
            let members: Vec<_> = rows.iter().map(|r| r.aliases.join(", ")).collect();
            output::table(
                &options,
                ["Group", "Aliases"],
                rows.iter()
                    .zip(&members)
                    .map(|(r, m)| [Some(r.name), Some(m.as_str())]),
            );
        }
        return ExitCode::SUCCESS;
    }
    let name = &words[1];
    let result = Client::edit(|inventory, settings| {
        let org = &mut settings.organization;
        let change = match action {
            "move" => {
                for alias in &words[2..] {
                    if !inventory.contains(alias) {
                        errors.push(Error {
                            code: "unknown_alias",
                            alias: Some(alias.clone()),
                            ..Error::input(format!("Unknown SSH alias: {alias}"))
                        });
                    }
                }
                org.move_to_group(name, if errors.is_empty() { &words[2..] } else { &[] })
            }
            "rename" => {
                if let Some(new) = words.get(2)
                    && let Err(messages) = org.rename_group(name, new)
                {
                    errors.extend(messages.into_iter().map(Error::input));
                }
                Ok(())
            }
            "remove" => org.remove_group(name),
            _ => org.create_group(name),
        };
        if let Err(message) = change {
            errors.push(Error::input(message));
        }
        if !errors.is_empty() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(())
    });
    if !errors.is_empty() {
        return output::failure(command, options.json, 2, &errors);
    }
    if let Err(e) = result {
        return output::failure(
            command,
            options.json,
            1,
            &[Error {
                code: "settings_write",
                ..Error::input(e.to_string())
            }],
        );
    }
    let name = if action == "rename" { &words[2] } else { name };
    if options.json {
        output::report(command, "success", serde_json::json!({"name":name}), &[]);
    } else {
        output::line(format_args!("Saved group changes for {name}."));
    }
    ExitCode::SUCCESS
}
