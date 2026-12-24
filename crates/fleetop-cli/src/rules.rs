use crate::{
    Options,
    output::{self, Error},
};
use fleetop_core::daemon::Client;
use std::process::ExitCode;

const IGNORE: &str = "Exclude a user's exact command from resource counts, including future runs.

Usage: fleetop ignore [OPTIONS] ALIAS PID

Arguments:
  ALIAS  Unhidden SSH alias
  PID    Positive process ID from a live sample with known user and command

Starts monitoring all unhidden servers. All matching jobs are ignored immediately.
Measured memory and utilization are unchanged. See ps --ignored for rule IDs.

Examples:
  fleetop ignore train 124";

const UNIGNORE: &str = "Restore all jobs matching a saved rule, even after the original PID exits.

Usage: fleetop unignore [OPTIONS] ALIAS ID

Arguments:
  ALIAS  SSH alias
  ID     Rule ID shown by ps --ignored for this alias

Does not start monitoring.

Examples:
  fleetop unignore train 14cc9d0123";

pub fn run(
    command: &str,
    mut options: Options,
    args: Vec<String>,
    mut errors: Vec<Error>,
) -> ExitCode {
    let ignore = command == "ignore";
    let mut values = vec![];
    for arg in args {
        if options.flag(&arg) {
            continue;
        }
        if arg.starts_with('-') {
            errors.push(Error::input(format!("Unknown option: {arg}")));
        } else {
            values.push(arg);
        }
    }
    let alias = values.first().cloned().unwrap_or_default();
    let value = values.get(1).cloned().unwrap_or_default();
    let pid = value.parse::<u32>().ok().filter(|n| *n > 0);
    if !options.help {
        if alias.is_empty() {
            errors.push(Error::input("Specify an SSH alias."));
        } else {
            match Client::inventory() {
                Ok((aliases, layout))
                    if !aliases.contains(&alias) || (ignore && layout.hidden.contains(&alias)) =>
                {
                    errors.push(Error::input(format!(
                        "Unknown or unavailable SSH alias: {alias}"
                    )))
                }
                Err(e) => {
                    return output::failure(
                        command,
                        options.json,
                        1,
                        &[Error {
                            code: "settings_read",
                            message: e.to_string(),
                            alias: None,
                            vendor: None,
                        }],
                    );
                }
                _ => (),
            }
        }
        if ignore && pid.is_none() {
            errors.push(Error::input("Specify a positive PID."));
        }
        if !ignore && value.is_empty() {
            errors.push(Error::input("Specify a rule ID from ps --ignored."));
        }
        for extra in values.iter().skip(2) {
            errors.push(Error::input(format!("Unexpected argument: {extra}")));
        }
    }
    if !errors.is_empty() {
        return output::failure(command, options.json, 2, &errors);
    }
    if options.help {
        println!(
            "{}\n\nOptions:\n  --json      Print the result as JSON\n  --wide      Show untruncated output\n  --no-color  Disable color\n  -h, --help  Show this guide",
            if ignore { IGNORE } else { UNIGNORE }
        );
        return ExitCode::SUCCESS;
    }
    let result = if ignore {
        Client::ignore(alias.clone(), pid.unwrap())
    } else {
        Client::unignore(alias.clone(), value)
    };
    if let Err(e) = result {
        return output::failure(
            command,
            options.json,
            1,
            &[Error {
                code: "rule_error",
                message: format!("{alias}: {e}"),
                alias: Some(alias),
                vendor: None,
            }],
        );
    }
    if options.json {
        output::report(command, "success", serde_json::json!({"alias": alias}), &[]);
    } else {
        output::line(format!(
            "{alias}: {}",
            if ignore {
                "Command ignored."
            } else {
                "Rule removed."
            }
        ));
    }
    ExitCode::SUCCESS
}
