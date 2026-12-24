use crate::{
    Options,
    output::{self, Error},
};

use fleetop_core::{
    daemon::Client,
    settings::{GroupScope, Organization},
};
use serde::Serialize;
use std::process::ExitCode;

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

pub fn validate_groups(scope: &GroupScope, settings: &Organization, errors: &mut Vec<Error>) {
    for group in &scope.groups {
        if group != "Hosts" && !settings.groups().any(|name| name == group) {
            errors.push(Error {
                code: "unknown_group",
                ..Error::input(format!("Unknown group: {group}"))
            });
        }
    }
}

#[derive(Serialize)]
struct Host<'a> {
    alias: &'a str,
    display_name: &'a str,
    group: &'a str,
    pinned: bool,
    hidden: bool,
}

pub fn run(mut options: Options, args: Vec<String>, mut errors: Vec<Error>) -> ExitCode {
    let mut selected = vec![];
    let mut scope = GroupScope::default();
    let mut require_match = false;
    let mut search = None;
    let mut args = args.into_iter().peekable();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            _ if options.flag(&arg) => (),
            "--pinned" => scope.pinned = true,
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
                    scope.groups.push(value);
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
    if !selected.is_empty() && !scope.groups.is_empty() {
        errors.push(Error::input("Do not combine aliases with --group."));
    }
    if options.help {
        if !errors.is_empty() {
            return output::failure("hosts", options.json, 2, &errors);
        }
        println!("{HELP}");
        return ExitCode::SUCCESS;
    }
    let (aliases, settings) = match Client::inventory() {
        Ok(current) => current,
        Err(message) => {
            let code = if errors.is_empty() { 1 } else { 2 };
            errors.push(Error {
                code: "settings_read",
                vendor: None,
                message: message.to_string(),
                alias: None,
            });
            return output::failure("hosts", options.json, code, &errors);
        }
    };
    for alias in &selected {
        if !aliases.contains(alias) {
            errors.push(Error {
                code: "unknown_alias",
                vendor: None,
                message: format!("Unknown SSH alias: {alias}"),
                alias: Some(alias.clone()),
            });
        }
    }
    validate_groups(&scope, &settings, &mut errors);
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
                && scope.matches(&settings, row.alias)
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
