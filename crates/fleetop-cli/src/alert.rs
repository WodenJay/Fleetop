use crate::{
    Options,
    output::{self, Error},
};
use fleetop_core::daemon::{Alert, AlertTarget, Client};
use serde_json::{Value, json};
use std::{io, process::ExitCode};

fn help(action: &str) {
    let (purpose, usage, example) = match action {
        "list" => (
            "Show waiting and triggered alerts, including IDs and trigger details.\nDoes not start monitoring.",
            "list",
            "list --json",
        ),
        "add" => (
            "Register one alert. Omit targets to follow all visible servers, including future discoveries.\n--group NAME follows visible members of one original group, including pinned members.\nUse SSH aliases instead for a fixed selection. Starts monitoring if needed.\nReturns immediately. The first server meeting all conditions in two consecutive live samples wins.\nHiding a server removes it from a fixed set. Hiding the last fixed server cancels that alert.\nRepeating the request returns the same waiting alert. Closing Fleetop clients keeps it active.\nUse fleetop free for current availability or fleetop free --watch for live updates.",
            "add [<ALIAS>... | --group NAME] [OPTIONS]\n\nConditions (all must match):\n  --vendor NAME     nvidia, amd, ascend or tpu\n  --model TEXT      Model substring, ignoring case\n  --min-count N     Minimum free devices on one server from one vendor (positive integer, default 1)\n  --min-memory SIZE Minimum remaining per device (positive integer in MiB or GiB; 1 GiB = 1024 MiB). Unknown capacity cannot qualify with this option.",
            "add train eval --vendor nvidia --model H100 --min-count 4 --min-memory 64GiB\n  fleetop alert add --group Lab --model H100\n  fleetop alert add",
        ),
        "remove" => (
            "Cancel a waiting alert or delete a triggered record. Use the full ID from alert list.\nDoes not start monitoring.",
            "remove <ID>",
            "remove 9eb285ec21df42d1913874d8f03fd7c8",
        ),
        _ => (
            "Manage availability alerts shared with the desktop.\n\nCommands:\n  list    Show waiting and triggered alerts\n  add     Register one alert for one or more servers\n  remove  Cancel or delete an alert by ID",
            "<COMMAND> [ALIAS...|ID]",
            "add train",
        ),
    };
    output::line(format!(
        "{purpose}\n\nUsage: fleetop alert [OPTIONS] {usage}\n\nOptions:\n  --json      Print results as JSON\n  -h, --help  Show this guide\n  --          Treat remaining arguments as literal values\n\nExamples:\n  fleetop alert {example}"
    ));
}

fn record(alert: &Alert, gpu: bool) -> Value {
    let mut row = json!(alert);
    row["state"] = json!(if alert.triggered.is_some() {
        "triggered"
    } else if !gpu {
        "paused"
    } else {
        "waiting"
    });
    row
}

fn show(alert: &Alert, gpu: bool) {
    let state = if alert.triggered.is_some() {
        "Triggered"
    } else if !gpu {
        "Paused (GPU Monitoring is off)"
    } else {
        "Waiting"
    };
    let clean = |s: &str| s.replace(char::is_control, " ");
    output::line(format!(
        "{state}  {}  {}  {}",
        clean(&alert.id),
        clean(&alert.targets.label()),
        clean(&alert.condition.label())
    ));
    if let Some(trigger) = &alert.triggered {
        output::line(format!(
            "  {}  {}  {}",
            clean(&trigger.at),
            clean(&trigger.alias),
            clean(&trigger.device_labels())
        ));
    }
}

pub fn run(mut options: Options, args: Vec<String>, mut errors: Vec<Error>) -> ExitCode {
    let mut values = Vec::new();
    let mut literal = false;
    let mut args = args.into_iter().peekable();
    let mut scope = fleetop_core::settings::GroupScope::default();
    let mut filter = fleetop_core::filter::Filter::default();
    while let Some(arg) = args.next() {
        if !literal && arg == "--" {
            literal = true;
        } else if literal || !arg.starts_with('-') {
            values.push(arg);
        } else if !options.flag(&arg)
            && !(values.first().is_some_and(|action| action == "add")
                && crate::filters::flag(
                    "alert add",
                    &arg,
                    &mut args,
                    &mut scope,
                    &mut filter,
                    &mut errors,
                ))
        {
            errors.push(Error::input(format!("Unexpected option: {arg}")));
        }
    }
    let action = values.first().map_or("", String::as_str);
    let command = format!("alert {action}");
    let command = command.trim_end();
    if !matches!(action, "" | "list" | "add" | "remove") {
        errors.push(Error::input(format!("Unknown alert command: {action}")));
    }
    if options.help || action.is_empty() {
        if !errors.is_empty() {
            return output::failure(command, options.json, 2, &errors);
        }
        help(action);
        return ExitCode::SUCCESS;
    }
    if action != "add" {
        for arg in values.iter().skip(if action == "list" { 1 } else { 2 }) {
            errors.push(Error::input(format!("Unexpected argument: {arg}")));
        }
    }
    let value = values.get(1);
    let json = options.json;
    let failure = |e: io::Error| {
        let invalid = e.kind() == io::ErrorKind::InvalidInput;
        let alias = if action == "add" && values.len() == 2 {
            value.cloned()
        } else {
            None
        };
        output::failure(
            command,
            json,
            if invalid { 2 } else { 1 },
            &[Error {
                code: match (invalid, action) {
                    (true, "remove") => "unknown_alert",
                    (true, _) => "invalid_target",
                    _ => "alert_error",
                },
                alias,
                ..Error::input(e.to_string())
            }],
        )
    };
    match (action, value) {
        ("remove", None) => errors.push(Error::input("Missing alert ID.")),
        ("add", _) => {
            if scope.groups.len() > 1 || (!scope.groups.is_empty() && value.is_some()) {
                errors.push(Error::input("Choose one --group or SSH aliases, not both."));
            }
            let (aliases, settings) = match Client::inventory() {
                Ok(current) => current,
                Err(_) if !errors.is_empty() => return output::failure(command, json, 2, &errors),
                Err(ref e) if let Some(code) = options.mismatch(command, e) => return code,
                Err(e) => return failure(e),
            };
            for name in &scope.groups {
                if name != "Hosts" && !settings.groups().any(|group| group == name) {
                    errors.push(Error::input(format!("Unknown group: {name}")));
                }
            }
            for alias in &values[1..] {
                if !aliases.contains(alias) {
                    errors.push(Error {
                        code: "unknown_alias",
                        alias: Some(alias.clone()),
                        ..Error::input(format!("Unknown SSH alias: {alias}"))
                    });
                } else if settings.hidden.contains(alias) {
                    errors.push(Error {
                        code: "hidden_alias",
                        alias: Some(alias.clone()),
                        ..Error::input(format!(
                            "Hidden server: {alias}. Run fleetop unhide {alias} first."
                        ))
                    });
                }
            }
        }
        _ if let Some(code) = options.preflight(command, &errors) => return code,
        _ => (),
    }
    if !errors.is_empty() {
        return output::failure(command, options.json, 2, &errors);
    }
    match (action, value) {
        ("add", _) => {
            if let Some(code) = options.require_gpu(command) {
                return code;
            }
            let target = if let Some(group) = scope.groups.pop() {
                AlertTarget::Group(group)
            } else if value.is_some() {
                AlertTarget::Fixed(values[1..].to_vec())
            } else {
                AlertTarget::AllVisible
            };
            let mut client = match Client::start() {
                Ok(client) => client,
                Err(ref e) if let Some(code) = options.mismatch(command, e) => return code,
                Err(e) => return failure(e),
            };
            let alert = match client
                .add_alert(target, fleetop_core::daemon::Condition::from_filter(filter))
            {
                Ok(Some(alert)) => alert,
                Ok(None) => return failure(io::Error::other("Missing alert record.")),
                Err(e) => return failure(e),
            };
            if options.json {
                output::report(command, "success", record(&alert, true), &[]);
            } else {
                show(&alert, true);
            }
        }
        ("remove", Some(id)) => {
            if let Err(e) = Client::remove_alert(id) {
                return failure(e);
            }
            if options.json {
                output::report(command, "success", json!({"id": id}), &[]);
            } else {
                output::line(format!("Removed alert {id}"));
            }
        }
        _ => {
            let alerts = match Client::alerts() {
                Ok(alerts) => alerts,
                Err(e) => return failure(e),
            };
            let gpu = match Client::monitoring() {
                Ok(mode) => mode.gpu(),
                Err(e) => return failure(e),
            };
            if options.json {
                output::report(
                    command,
                    "success",
                    json!({"alerts": alerts.iter().map(|alert| record(alert, gpu)).collect::<Vec<_>>() }),
                    &[],
                );
            } else if alerts.is_empty() {
                output::line("No alerts.");
            } else {
                for alert in &alerts {
                    show(alert, gpu);
                }
            }
        }
    }
    ExitCode::SUCCESS
}
