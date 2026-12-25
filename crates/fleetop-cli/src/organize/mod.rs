pub(super) mod group;
pub(super) mod note;
pub(super) mod visibility;

use crate::{
    Options,
    output::{self, Error},
};
use fleetop_core::{
    daemon::Client,
    settings::{Organization, PINNED},
};
use std::{io, process::ExitCode};

fn unknown_aliases<'a>(
    aliases: &'a [String],
    inventory: &'a [String],
) -> impl Iterator<Item = Error> + 'a {
    aliases
        .iter()
        .filter(|alias| !inventory.contains(alias))
        .map(|alias| Error {
            code: "unknown_alias",
            alias: Some(alias.clone()),
            ..Error::input(format!("Unknown SSH alias: {alias}"))
        })
}

fn validate_batch(
    command: &str,
    options: &mut Options,
    aliases: &[String],
    mut errors: Vec<Error>,
) -> Result<(), ExitCode> {
    if let Some(code) = options.preflight(command, &errors) {
        return Err(code);
    }
    let json = options.json;
    match Client::inventory() {
        Ok((inventory, _)) => errors.extend(unknown_aliases(aliases, &inventory)),
        Err(e) => {
            let code = if errors.is_empty() { 1 } else { 2 };
            errors.push(Error {
                code: "settings_read",
                ..Error::input(e.to_string())
            });
            return Err(output::failure(command, json, code, &errors));
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(output::failure(command, json, 2, &errors))
    }
}

fn edit(aliases: &[String], change: impl FnOnce(&mut Organization)) -> io::Result<()> {
    Client::edit(|inventory, settings| {
        // SSH configuration can change between argument validation and the edit.
        if let Some(error) = unknown_aliases(aliases, inventory).next() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, error.message));
        }
        change(&mut settings.organization);
        Ok(())
    })
}

fn help(command: &str) {
    let (purpose, usage, example) = match command {
        "rename" => (
            "Set a display name without changing the SSH alias. Use --clear or an empty\nname to restore the alias.",
            "ALIAS (NAME | --clear)",
            "train 'Training server'",
        ),
        "pin" => (
            "Pin servers to the top without changing their original group positions.",
            "ALIAS...",
            "train eval",
        ),
        _ => (
            "Unpin servers to restore their original group positions.",
            "ALIAS...",
            "train eval",
        ),
    };
    println!(
        "{purpose}

Usage: fleetop {command} [OPTIONS] {usage}

Options:
  --json      Print results as JSON
  -h, --help  Show this guide

Use exact SSH aliases from fleetop hosts. All must be valid. Changes are
shared with the dashboard and saved without starting monitoring.

Examples:
  fleetop {command} {example}"
    );
}

pub fn run(
    command: &str,
    mut options: Options,
    args: Vec<String>,
    mut errors: Vec<Error>,
) -> ExitCode {
    let mut aliases = vec![];
    let mut clear = false;
    for arg in args {
        match arg.as_str() {
            _ if options.flag(&arg) => (),
            "--clear" if command == "rename" => clear = true,
            _ if arg.starts_with('-') => {
                errors.push(Error::input(format!("Unknown option: {arg}")))
            }
            _ => aliases.push(arg),
        }
    }
    if options.help && errors.is_empty() {
        help(command);
        return ExitCode::SUCCESS;
    }
    let mut name = String::new();
    if command == "rename" {
        if aliases.len() != if clear { 1 } else { 2 } {
            errors.push(Error::input(
                "Use rename ALIAS NAME or rename ALIAS --clear.",
            ));
        }
        if aliases.len() > 1 {
            name = aliases.remove(1);
            aliases.truncate(1);
        }
    } else if aliases.is_empty() {
        errors.push(Error::input("Specify at least one SSH alias."));
    }
    if let Err(code) = validate_batch(command, &mut options, &aliases, errors) {
        return code;
    }
    let mut rows = vec![];
    let result = edit(&aliases, |org| {
        for alias in &aliases {
            match command {
                "rename" => org.rename(alias, &name),
                "pin" if !org.pinned(alias) => org.place(alias, PINNED, None),
                "unpin" => org.unpin(alias),
                _ => (),
            }
            rows.push(serde_json::json!({"alias": alias, "display_name": org.display_name(alias), "pinned": org.pinned(alias)}));
        }
    });
    if let Err(e) = result {
        let code = if e.kind() == io::ErrorKind::InvalidInput {
            2
        } else {
            1
        };
        return output::failure(
            command,
            options.json,
            code,
            &[Error {
                code: "settings_write",
                ..Error::input(format!("Cannot save settings: {e}"))
            }],
        );
    }
    if options.json {
        output::report(command, "success", rows, &[]);
    } else {
        output::line(format_args!("Saved settings for {}.", aliases.join(", ")));
    }
    ExitCode::SUCCESS
}
