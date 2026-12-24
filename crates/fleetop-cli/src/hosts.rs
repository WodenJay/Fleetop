use crate::{
    Options,
    output::{self, Error},
};

use fleetop_core::{
    inventory,
    settings::{self, Organization},
};
use serde::Serialize;
use std::{path::PathBuf, process::ExitCode};

const HELP: &str =
    "List current SSH aliases, including hidden servers, without connecting or starting monitoring.

Usage: fleetop hosts [OPTIONS] [ALIAS...]

Arguments:
  ALIAS...          Exact SSH aliases from user or system config (default: all)

Options:
  --group NAME      Select an original group, including Hosts. Repeat for a union.
  --pinned          Only show members of the Pin group
  --search TEXT     Match part of an alias, display name or group, ignoring case
  --require-match   Exit with code 5 instead of 0 if no rows match
  --json            Print complete results as JSON
  --wide            Show full table values without truncation
  --no-color        Disable terminal color (also set NO_COLOR; redirected output is plain)
  -h, --help        Show this guide

Use aliases or --group, not both. Other filters narrow the selection.

Examples:
  fleetop hosts
  fleetop hosts train eval --wide
  fleetop hosts --group Lab --pinned --search gpu --json";

#[derive(Serialize)]
struct Host<'a> {
    alias: &'a str,
    display_name: &'a str,
    group: &'a str,
    pinned: bool,
    hidden: bool,
}

fn current() -> Result<(Vec<String>, Organization), String> {
    let (aliases, path) = if let Some(home) = std::env::var_os("FLEETOP_HOME") {
        let home = PathBuf::from(home);
        (
            inventory::aliases(Some(&home), Some(&home.join("system"))),
            home.join("Fleetop/layout.json"),
        )
    } else {
        (
            inventory::discover(),
            settings::path().ok_or("No settings directory")?,
        )
    };
    let settings = settings::load(&path)
        .map_err(|e| format!("Cannot load settings from {}: {e}", path.display()))?;
    Ok((aliases, settings))
}

pub fn run(mut options: Options, args: Vec<String>, mut errors: Vec<Error>) -> ExitCode {
    let mut selected = vec![];
    let mut groups = vec![];
    let mut pinned = false;
    let mut require_match = false;
    let mut search = None;
    let mut args = args.into_iter().peekable();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            _ if options.flag(&arg) => (),
            "--pinned" => pinned = true,
            "--require-match" => require_match = true,
            "--group" | "--search" => {
                let Some(value) = args
                    .next_if(|s| !s.starts_with('-'))
                    .filter(|s| !s.trim().is_empty())
                else {
                    errors.push(Error::input(format!("{arg} needs a non-empty value.")));
                    continue;
                };
                if arg == "--group" {
                    groups.push(value);
                } else if search.replace(value.to_lowercase()).is_some() {
                    errors.push(Error::input("Use --search only once."));
                }
            }
            _ if arg.starts_with('-') => {
                errors.push(Error::input(format!("Unknown option: {arg}")))
            }
            _ => selected.push(arg),
        }
    }
    if !selected.is_empty() && !groups.is_empty() {
        errors.push(Error::input("Do not combine aliases with --group."));
    }
    if options.help {
        if !errors.is_empty() {
            return output::failure("hosts", options.json, 2, &errors);
        }
        println!("{HELP}");
        return ExitCode::SUCCESS;
    }
    let (aliases, settings) = match current() {
        Ok(current) => current,
        Err(message) => {
            let code = if errors.is_empty() { 1 } else { 2 };
            errors.push(Error {
                code: "settings_read",
                message,
                alias: None,
            });
            return output::failure("hosts", options.json, code, &errors);
        }
    };
    for alias in &selected {
        if !aliases.contains(alias) {
            errors.push(Error {
                code: "unknown_alias",
                message: format!("Unknown SSH alias: {alias}"),
                alias: Some(alias.clone()),
            });
        }
    }
    for group in &groups {
        if group != "Hosts" && !settings.groups().any(|name| name == group) {
            errors.push(Error {
                code: "unknown_group",
                message: format!("Unknown group: {group}"),
                alias: None,
            });
        }
    }
    if !errors.is_empty() {
        return output::failure("hosts", options.json, 2, &errors);
    }
    let rows: Vec<_> = aliases
        .iter()
        .map(|alias| Host {
            alias,
            display_name: settings.display_name(alias),
            group: settings.original_group(alias),
            pinned: settings.pinned(alias),
            hidden: settings.hidden.contains(alias),
        })
        .filter(|row| {
            (selected.is_empty() || selected.iter().any(|a| a == row.alias))
                && (groups.is_empty() || groups.iter().any(|g| g == row.group))
                && (!pinned || row.pinned)
                && search.as_ref().is_none_or(|s| {
                    [row.alias, row.display_name, row.group]
                        .iter()
                        .any(|field| field.to_lowercase().contains(s))
                })
        })
        .collect();
    let no_match = rows.is_empty() && require_match;
    if options.json {
        output::report("hosts", "success", rows, &[]);
    } else if rows.is_empty() {
        println!("No matching servers.");
    } else {
        output::table(
            &options,
            ["Alias", "Display name", "Group", "Pinned", "Hidden"],
            rows.iter().map(|row| {
                [
                    row.alias,
                    row.display_name,
                    row.group,
                    if row.pinned { "yes" } else { "no" },
                    if row.hidden { "yes" } else { "no" },
                ]
                .map(Some)
            }),
        );
    }
    if no_match {
        ExitCode::from(5)
    } else {
        ExitCode::SUCCESS
    }
}
