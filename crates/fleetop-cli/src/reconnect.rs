use crate::{
    Options,
    output::{self, Error},
};
use fleetop_core::daemon::{Client, Outcome};
use std::process::ExitCode;

const HELP: &str = "Retry failed SSH connections and renew their two automatic retries.

Usage: fleetop reconnect [OPTIONS] [ALIAS...]

Arguments:
  ALIAS...     Unhidden SSH aliases (default: all failed servers)

Options:
  --json       Print results and errors as JSON
  --wide       Show full table values without truncation
  --no-color   Disable terminal color (also set NO_COLOR)
  -h, --help   Show this guide

Starts monitoring if needed. Skips online servers and connections already
in progress. Waits up to 15 seconds for the requested attempts.

Examples:
  fleetop reconnect
  fleetop reconnect train eval --json";

pub fn run(mut options: Options, args: Vec<String>, mut errors: Vec<Error>) -> ExitCode {
    let mut aliases = vec![];
    for arg in args {
        if options.flag(&arg) {
            continue;
        }
        if arg.starts_with('-') {
            errors.push(Error::input(format!("Unknown option: {arg}")));
        } else {
            aliases.push(arg);
        }
    }
    if let Some(code) = options.validate_scope("reconnect", &aliases, &[], &mut errors) {
        return code;
    }
    if options.help {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    }
    let failure = |e: std::io::Error| {
        output::failure(
            "reconnect",
            options.json,
            1,
            &[Error {
                code: "daemon_error",
                ..Error::input(e.to_string())
            }],
        )
    };
    let mut client = match Client::start() {
        Ok(client) => client,
        Err(ref e) if let Some(code) = options.mismatch("reconnect", e) => return code,
        Err(e) => return failure(e),
    };
    let rows = match client.reconnect_and_wait(aliases) {
        Ok(rows) => rows,
        Err(e) => return failure(e),
    };
    for row in &rows {
        if let Some(message) = &row.error {
            errors.push(Error {
                code: if row.outcome == Outcome::Retrying {
                    "timeout"
                } else {
                    "unreachable"
                },
                alias: Some(row.alias.clone()),
                vendor: None,
                message: format!("{}: {message}", row.alias),
            });
        }
    }
    let (status, code) = if errors.is_empty() {
        ("success", 0)
    } else if errors.len() == rows.len() {
        ("error", 1)
    } else {
        ("partial", 3)
    };
    if options.json {
        output::report(
            "reconnect",
            status,
            serde_json::json!({"servers":rows}),
            &errors,
        );
    } else if rows.is_empty() {
        output::line(format_args!("No failed servers."));
    } else {
        output::table(
            &options,
            ["Alias", "Outcome"],
            rows.iter().map(|row| {
                [
                    Some(row.alias.as_str()),
                    Some(match row.outcome {
                        Outcome::AlreadyOnline => "Already online",
                        Outcome::Connecting => "Already connecting",
                        Outcome::Retrying => "Retrying",
                        Outcome::Recovered => "Recovered",
                        Outcome::Failed => "Failed",
                    }),
                ]
            }),
        );
        for error in errors {
            eprintln!("{}", error.message);
        }
    }
    ExitCode::from(code)
}
