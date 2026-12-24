use crate::{
    Options,
    output::{self, Error},
    watch,
};
use fleetop_core::{
    daemon::{Client, State, Status, StatusOptions},
    model::{Measurement, Occupancy},
};
use std::{process::ExitCode, time::Duration};

const HELP: &str = "Show connectivity, CPU, memory and accelerator usage.

Usage: fleetop status [OPTIONS] [ALIAS...]

Arguments:
  ALIAS...          Unhidden SSH aliases (default: all unhidden servers)

Options:
{watch_help}
  --fresh           Wait for a completed sample after this request
  --timeout SEC     Maximum wait across servers, positive seconds (default: 15)
                    Both options apply to the first round of a watch.
  --by-user         Add server, device and process counts and attributable
                    memory per active login across the selected servers
  --require-match   Exit with code 5 instead of 0 when no servers match
  --json            Print complete results as JSON
  --wide            Show full table values without truncation
  --no-color        Disable terminal color (also set NO_COLOR)
  -h, --help        Show this guide

Starts background monitoring for all unhidden servers, even when you select
one alias. Reuses connected samples up to 3 seconds old. Mine counts devices
used by your SSH login on each server. Partial memory includes only known
amounts. An em dash means no reliable amount is available.

Examples:
  fleetop status
  fleetop status train eval --by-user --json
  fleetop status --watch --interval 0.5 --count 10";

pub fn run(
    command: &str,
    mut options: Options,
    args: Vec<String>,
    mut errors: Vec<Error>,
) -> ExitCode {
    let mut aliases = vec![];
    let mut require_match = false;
    let mut by_user = false;
    let mut share = false;
    let mut watch = watch::Watch::default();
    let mut query = StatusOptions::default();
    let mut ps = crate::ps::Flags::default();
    let mut timeout = None;
    let mut args = args.into_iter().peekable();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            _ if watch.flag(&arg, &mut args, &mut errors) => (),
            _ if options.flag(&arg) => (),
            _ if command == "ps" && ps.flag(&arg, &mut args, &mut errors) => (),
            "--require-match" => require_match = true,
            "--fresh" => query.fresh = true,
            "--timeout" => {
                let value = args
                    .next_if(|s| !s.starts_with('-') || s.parse::<f64>().is_ok())
                    .and_then(|s| s.parse().ok())
                    .and_then(|s| Duration::try_from_secs_f64(s).ok())
                    .filter(|d| {
                        !d.is_zero() && std::time::Instant::now().checked_add(*d).is_some()
                    });
                if let Some(value) = value {
                    if timeout.replace(value).is_some() {
                        errors.push(Error::input("Use --timeout only once."));
                    }
                    query.timeout = value;
                } else {
                    errors.push(Error::input(
                        "--timeout needs a positive number of seconds.",
                    ));
                }
            }
            "--by-user" if command == "status" => by_user = true,
            "--share" if command == "free" => share = true,
            "--pinned" if matches!(command, "devices" | "free" | "ps") => query.pinned = true,
            "--group" if matches!(command, "devices" | "free" | "ps") => {
                if let Some(name) = args.next_if(|s| !s.starts_with('-') && !s.trim().is_empty()) {
                    query.groups.push(name);
                } else {
                    errors.push(Error::input("--group needs a group name."));
                }
            }
            _ if arg.starts_with('-') => {
                errors.push(Error::input(format!("Unknown option: {arg}")))
            }
            _ => aliases.push(arg),
        }
    }
    watch.validate(&mut errors);
    if share && options.json {
        errors.push(Error::input("Do not combine --share with --json."));
    }
    if !aliases.is_empty() && !query.groups.is_empty() {
        errors.push(Error::input("Do not combine --group with SSH aliases."));
    }
    if !options.help && (!aliases.is_empty() || !query.groups.is_empty()) {
        match Client::inventory() {
            Ok((inventory, settings)) => {
                for name in &query.groups {
                    if name != "Hosts" && !settings.groups().any(|g| g == name) {
                        errors.push(Error::input(format!("Unknown group: {name}")));
                    }
                }
                for alias in &aliases {
                    if !inventory.contains(alias) || settings.hidden.contains(alias) {
                        errors.push(Error {
                            code: "unknown_alias",
                            vendor: None,
                            alias: Some(alias.clone()),
                            message: format!("Unknown or hidden SSH alias: {alias}"),
                        });
                    }
                }
            }
            Err(e) => {
                let code = if errors.is_empty() { 1 } else { 2 };
                errors.push(Error {
                    code: "settings_read",
                    vendor: None,
                    message: e.to_string(),
                    alias: None,
                });
                return output::failure(command, options.json, code, &errors);
            }
        }
    }
    if !errors.is_empty() {
        return output::failure(command, options.json, 2, &errors);
    }
    if options.help {
        let help = match command {
            "devices" => crate::devices::HELP,
            "free" => crate::free::HELP,
            "ps" => crate::ps::HELP,
            _ => HELP,
        };
        println!("{}", help.replace("{watch_help}", watch::HELP));
        return ExitCode::SUCCESS;
    }
    if command == "ps" {
        query.jobs = ps.jobs();
    }
    let display = |status: &Status| {
        if command == "ps" {
            ps.report(&options, status, require_match)
        } else {
            report(
                command,
                &options,
                status,
                require_match,
                by_user,
                share,
                &aliases,
            )
        }
    };
    let result = if watch.enabled {
        watch.run(aliases.clone(), query, options.json, display)
    } else {
        Client::start()
            .and_then(|mut c| c.status_with(&aliases, query))
            .map(|status| display(&status))
    };
    match result {
        Ok(code) => code,
        Err(e) => output::failure(
            command,
            options.json,
            1,
            &[Error {
                code: "daemon_error",
                vendor: None,
                message: e.to_string(),
                alias: None,
            }],
        ),
    }
}

fn report(
    command: &str,
    options: &Options,
    status: &Status,
    require_match: bool,
    by_user: bool,
    share: bool,
    aliases: &[String],
) -> ExitCode {
    let mut errors = vec![];
    let mut usable = false;
    for row in &status.servers {
        if let Some(message) = &row.error {
            errors.push(Error {
                vendor: None,
                code: if row.state == State::Unreachable {
                    "unreachable"
                } else {
                    "timeout"
                },
                alias: Some(row.alias.clone()),
                message: format!("{}: {message}", row.alias),
            });
        }
        let diagnostics = if command == "devices" {
            status.device_diagnostics(&row.alias)
        } else {
            &row.diagnostics
        };
        let failures = diagnostics.iter().filter(|d| {
            d.code.is_failure()
                && (command != "free"
                    || matches!(
                        d.measurement,
                        Measurement::Inventory | Measurement::Processes
                    ))
        });
        usable |= row.error.is_none()
            && (command == "status"
                || failures.clone().next().is_none()
                || row
                    .devices
                    .iter()
                    .any(|d| command != "free" || d.occupancy != Occupancy::Unknown));
        for diagnostic in failures {
            errors.push(Error {
                code: "vendor_error",
                alias: Some(row.alias.clone()),
                vendor: Some(diagnostic.vendor),
                message: format!("{}: {}", row.alias, diagnostic.message()),
            });
        }
    }
    let free = (command == "free").then(|| status.free_devices());
    let empty = match command {
        "free" => free.as_ref().is_none_or(Vec::is_empty),
        "devices" => status.servers.iter().all(|s| s.devices.is_empty()),
        _ => status.servers.is_empty(),
    };
    let (outcome, code) = if errors.is_empty() {
        ("success", if require_match && empty { 5 } else { 0 })
    } else if !usable {
        ("error", 1)
    } else {
        ("partial", 3)
    };
    if let Some(mut servers) = free {
        if !aliases.is_empty() {
            servers.sort_by_key(|s| aliases.iter().position(|alias| alias == s.alias));
        }
        crate::free::report(options, &servers, share, outcome, &errors);
    } else if command == "devices" {
        crate::devices::report(options, status, outcome, &errors);
    } else if options.json {
        if by_user {
            let data = serde_json::json!({"servers": status.servers, "summary": status.summary, "users":status.users});
            output::report("status", outcome, data, &errors);
        } else {
            let data = serde_json::json!({"servers": status.servers, "summary": status.summary});
            output::report("status", outcome, data, &errors);
        }
    } else {
        render(options, status);
        if by_user {
            render_users(options, status);
        }
    }
    if !options.json {
        for error in errors {
            eprintln!("{}", error.message);
        }
    }
    ExitCode::from(code)
}

fn render_users(options: &Options, status: &Status) {
    let rows: Vec<_> = status
        .users
        .iter()
        .map(|(user, usage)| {
            let memory = usage.memory_mib.map(|mib| {
                if usage.memory_complete {
                    mib.to_string()
                } else {
                    format!("{mib} partial")
                }
            });
            [
                Some(user.clone()),
                Some(usage.servers.to_string()),
                Some(usage.devices.to_string()),
                Some(usage.processes.to_string()),
                memory,
            ]
        })
        .collect();
    output::table(
        options,
        ["User", "Servers", "Devices", "Processes", "Memory MiB"],
        rows.iter().map(|r| r.each_ref().map(Option::as_deref)),
    );
}

fn render(options: &Options, status: &Status) {
    let mib = |n: Option<u64>| n.map_or_else(|| "—".into(), |n| n.to_string());
    let rows: Vec<_> = status
        .servers
        .iter()
        .map(|s| {
            let state = match s.state {
                State::Online => "Online",
                State::Connecting => "Connecting",
                State::NeverSampled => "Never sampled",
                State::Stale => "Stale",
                State::Unreachable if s.retries_exhausted => "Retries exhausted",
                State::Unreachable => "Unreachable",
            };
            let devices = s
                .devices
                .iter()
                .map(|d| {
                    let occupancy = match d.occupancy {
                        Occupancy::Free => "free",
                        Occupancy::Taken => "taken",
                        Occupancy::Unknown => "unknown",
                    };
                    format!("{} {} {occupancy}", d.vendor.device_label(&d.id), d.model)
                })
                .collect::<Vec<_>>()
                .join(", ");
            [
                Some(s.alias.clone()),
                Some(state.into()),
                s.cpu_percent.map(|n| format!("{n}%")),
                (s.memory.total_mib.is_some() || s.memory.used_mib.is_some())
                    .then(|| format!("{}/{}", mib(s.memory.used_mib), mib(s.memory.total_mib))),
                (!devices.is_empty()).then_some(devices),
            ]
        })
        .collect();
    output::table(
        options,
        [
            "Alias",
            "State",
            "CPU",
            "RAM used/total MiB",
            "Accelerators",
        ],
        rows.iter().map(|r| r.each_ref().map(Option::as_deref)),
    );
    let summary = &status.summary;
    output::line(format_args!(
        "{} online, {} unreachable",
        summary.online, summary.unreachable
    ));
    for (vendor, counts) in &summary.vendors {
        output::line(format_args!(
            "{}: {} total, {} free, {} mine",
            vendor.label(),
            counts.devices,
            counts.free,
            counts.mine
        ));
    }
}
