use crate::{
    Options,
    output::{self, Error},
};
use fleetop_core::daemon::Client;
use std::{io, process::ExitCode};

pub fn run(
    command: &str,
    mut options: Options,
    args: Vec<String>,
    mut errors: Vec<Error>,
) -> ExitCode {
    let hidden = command == "hide";
    let mut aliases = Vec::new();
    for arg in args {
        if options.flag(&arg) {
            continue;
        }
        if arg.starts_with('-') {
            errors.push(Error::input(format!("Unknown option: {arg}")));
        } else if !aliases.contains(&arg) {
            aliases.push(arg);
        }
    }
    if options.help && errors.is_empty() {
        let purpose = if hidden {
            "Exclude servers from ordinary monitoring."
        } else {
            "Restore servers to ordinary monitoring."
        };
        println!(
            "{purpose}

Usage: fleetop {command} [OPTIONS] ALIAS...

Arguments:
  ALIAS...    One or more exact SSH aliases. All must exist.

Options:
  --json      Print the result as JSON
  --wide      Show full alias names
  --no-color  Disable terminal color (also set NO_COLOR)
  -h, --help  Show this guide

Changes take effect immediately without starting a stopped daemon.
Hidden servers remain in hosts and can still be queried or watched by alias.
Hiding a server permanently removes it from waiting alerts for specific
aliases. An alert is canceled when its last target is removed.

Examples:
  fleetop {command} train
  fleetop {command} train eval --json"
        );
        return ExitCode::SUCCESS;
    }
    if aliases.is_empty() {
        errors.push(Error::input("Specify at least one SSH alias."));
    } else {
        match Client::inventory() {
            Ok((inventory, _)) => {
                for alias in &aliases {
                    if !inventory.contains(alias) {
                        errors.push(Error {
                            code: "unknown_alias",
                            vendor: None,
                            alias: Some(alias.clone()),
                            message: format!("Unknown SSH alias: {alias}"),
                        });
                    }
                }
            }
            Err(e) => {
                let code = if errors.is_empty() { 1 } else { 2 };
                errors.push(Error {
                    code: "settings_read",
                    vendor: None,
                    alias: None,
                    message: e.to_string(),
                });
                return output::failure(command, options.json, code, &errors);
            }
        }
    }
    if !errors.is_empty() {
        return output::failure(command, options.json, 2, &errors);
    }
    let result = Client::edit(|inventory, settings| {
        for alias in &aliases {
            if !inventory.contains(alias) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("Unknown SSH alias: {alias}"),
                ));
            }
            if hidden {
                settings.organization.hidden.insert(alias.clone());
            } else {
                settings.organization.hidden.remove(alias);
            }
        }
        Ok(())
    });
    if let Err(e) = result {
        let invalid = e.kind() == io::ErrorKind::InvalidInput;
        return output::failure(
            command,
            options.json,
            if invalid { 2 } else { 1 },
            &[Error {
                code: if invalid {
                    "unknown_alias"
                } else {
                    "settings_write"
                },
                alias: None,
                vendor: None,
                message: e.to_string(),
            }],
        );
    }
    if options.json {
        output::report(
            command,
            "success",
            serde_json::json!({"aliases": aliases, "hidden": hidden}),
            &[],
        );
    } else {
        output::table(
            &options,
            ["Alias", "Hidden"],
            aliases.iter().map(|alias| {
                [
                    Some(alias.as_str()),
                    Some(if hidden { "yes" } else { "no" }),
                ]
            }),
        );
    }
    ExitCode::SUCCESS
}
