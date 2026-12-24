use crate::{
    Options,
    output::{self, Error},
};
use fleetop_core::daemon::Client;
use std::{io, process::ExitCode};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

fn help(action: &str) {
    let (purpose, usage, example) = match action {
        "get" => (
            "Show a note and its last change time.",
            "get <ALIAS>",
            "get train --json",
        ),
        "set" => (
            "Replace a note. Quote TEXT as one argument, including newlines.\nBlank text clears it. Unchanged text keeps the last change time.",
            "set <ALIAS> <TEXT>",
            "set train \"Reserved until Friday\"",
        ),
        "clear" => (
            "Remove a note and its last change time.",
            "clear <ALIAS>",
            "clear train",
        ),
        _ => (
            "Manage shared notes.\n\nCommands:\n  get    Read a note\n  set    Replace a note\n  clear  Remove a note",
            "<COMMAND> <ALIAS> [TEXT]",
            "get train",
        ),
    };
    output::line(format!(
        "{purpose}

Usage: fleetop note [OPTIONS] {usage}

Options:
  --json      Print results as JSON
  -h, --help  Show this guide
  --          Treat remaining arguments as literal values

Use an SSH alias for ALIAS. Hidden servers are allowed.
This command does not start monitoring.

Examples:
  fleetop note {example}"
    ));
}

pub fn run(mut options: Options, args: Vec<String>, mut errors: Vec<Error>) -> ExitCode {
    let mut values = Vec::new();
    let mut literal = false;
    for arg in args {
        if !literal && arg == "--" {
            literal = true;
        } else if literal || !arg.starts_with('-') {
            values.push(arg);
        } else if !options.flag(&arg) {
            errors.push(Error::input(format!("Unexpected option: {arg}")));
        }
    }
    let action = values.first().map_or("", String::as_str);
    if !matches!(action, "" | "get" | "set" | "clear") {
        errors.push(Error::input(format!("Unknown note command: {action}")));
    }
    let command = format!("note {action}");
    let command = command.trim_end();
    if options.help || action.is_empty() {
        if !errors.is_empty() {
            return output::failure(command, options.json, 2, &errors);
        }
        help(action);
        return ExitCode::SUCCESS;
    }
    let expected = if action == "set" { 3 } else { 2 };
    if values.len() < expected && action == "set" {
        errors.push(Error::input("Missing note text."));
    }
    for arg in values.iter().skip(expected) {
        errors.push(Error::input(format!("Unexpected argument: {arg}")));
    }
    let Some(alias) = values.get(1) else {
        errors.push(Error::input("Missing SSH alias."));
        return output::failure(command, options.json, 2, &errors);
    };
    let failure = |e: io::Error| {
        let invalid = e.kind() == io::ErrorKind::InvalidInput;
        output::failure(
            command,
            options.json,
            if invalid { 2 } else { 1 },
            &[Error {
                code: if invalid {
                    "unknown_alias"
                } else {
                    "settings_error"
                },
                message: e.to_string(),
                alias: Some(alias.clone()),
                vendor: None,
            }],
        )
    };
    let (aliases, organization) = match Client::inventory() {
        Ok(current) => current,
        Err(e) => return failure(e),
    };
    let unknown = || format!("Unknown SSH alias: {alias}");
    if !aliases.contains(alias) {
        errors.push(Error {
            code: "unknown_alias",
            alias: Some(alias.clone()),
            ..Error::input(unknown())
        });
    }
    if !errors.is_empty() {
        return output::failure(command, options.json, 2, &errors);
    }
    let mut note = organization.note(alias).cloned();
    if action != "get" {
        let text = values.get(2).map_or("", String::as_str);
        if let Err(e) = Client::edit(|aliases, settings| {
            if !aliases.contains(alias) {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, unknown()));
            }
            settings
                .organization
                .set_note(alias, text, OffsetDateTime::now_utc().unix_timestamp());
            note = settings.organization.note(alias).cloned();
            Ok(())
        }) {
            return failure(e);
        }
    }
    let updated_at = note.as_ref().and_then(|n| {
        OffsetDateTime::from_unix_timestamp(n.updated)
            .ok()?
            .format(&Rfc3339)
            .ok()
    });
    if options.json {
        output::report(
            command,
            "success",
            serde_json::json!({"alias":alias,"text":note.map(|n| n.text),"updated_at":updated_at}),
            &[],
        );
    } else if let Some(note) = note {
        output::line(format!(
            "{alias} · Updated {}\n{}",
            updated_at.as_deref().unwrap_or("—"),
            note.text
                .replace(|c: char| c.is_control() && !matches!(c, '\n' | '\t'), " ")
        ));
    } else {
        output::line(format!("{alias}: No note"));
    }
    ExitCode::SUCCESS
}
