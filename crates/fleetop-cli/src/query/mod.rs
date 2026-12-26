mod devices;
mod free;
mod inspect;
mod ps;
mod tui;
mod watch;

use crate::{
    Options,
    output::{self, Error},
};
use fleetop_core::{
    daemon::{Client, Jobs, Monitoring, Server, State, Status, StatusOptions},
    model::Occupancy,
};
use std::{process::ExitCode, time::Duration};

const HELP: &str = "Show connectivity, CPU, memory and accelerator usage.

Usage: fleetop status [OPTIONS] [ALIAS...]

Arguments:
  ALIAS...          SSH aliases (default: all unhidden servers)

Options:
{watch_help}
  --fresh           Wait for a completed sample after this request
  --timeout SEC     Maximum wait across servers, positive seconds (default: 15)
                    Both options apply to the first round of a watch.
  --group NAME      Select an original group (including Hosts). Repeat for a
                    union. Cannot be combined with aliases.
  --pinned          Limit results to members of the Pin group
{filter_help}
  --by-group        Add online, unreachable and device counts by original group
  --by-user         Add server, device and process counts and attributable
                    memory per active login across the selected servers
  --require-match   Exit with code 5 instead of 0 when no servers match
  --json            Print complete results as JSON
  --wide            Show full table values without truncation
  --no-color        Disable terminal color (also set NO_COLOR)
  -h, --help        Show this guide

Filters select whole server overviews, including all devices and co-users.
Starts background monitoring for all unhidden servers, even when you select
one alias. Named hidden servers are monitored only for the query or watch.
Reuses connected samples up to 15 seconds old. Mine counts devices
used by your SSH login on each server. Partial memory includes only known
amounts. An em dash means no reliable amount is available.

Examples:
  fleetop status
  fleetop status train eval --by-user --json
  fleetop status --group Lab --pinned --by-group
  fleetop status --watch --interval 0.5 --count 10";

pub fn run(
    command: &str,
    mut options: Options,
    args: Vec<String>,
    mut errors: Vec<Error>,
) -> ExitCode {
    use std::io::IsTerminal;
    let shortcut = command == "tui";
    let command = if shortcut { "status" } else { command };
    let mut interactive = shortcut;
    let mut aliases = vec![];
    let mut flags = ReportFlags::default();
    let mut watch = watch::Watch::default();
    let mut query = StatusOptions {
        device_rows: matches!(command, "devices" | "free"),
        free_only: command == "free",
        ..Default::default()
    };
    let mut timeout = None;
    let mut args = args.into_iter().peekable();
    while let Some(arg) = args.next() {
        let job_option = command == "ps" || (command == "inspect" && arg == "--full-command");
        match arg.as_str() {
            _ if watch.flag(&arg, &mut args, &mut errors) => (),
            _ if options.flag(&arg) => (),
            _ if job_option && flags.ps.flag(&arg, &mut args, &mut errors) => (),
            "--require-match" if command != "inspect" => flags.require_match = true,
            "--tui" => interactive = true,
            "--fresh" => query.fresh = true,
            "--history" if command == "inspect" => query.history = true,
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
            "--by-user" if command == "status" => flags.by_user = true,
            "--by-group" if command == "status" => flags.by_group = true,
            "--share" if command == "free" => flags.share = true,
            _ if crate::filters::flag(
                command,
                &arg,
                &mut args,
                &mut query.scope,
                &mut query.filter,
                &mut errors,
            ) => {}
            _ if arg.starts_with('-') => {
                errors.push(Error::input(format!("Unknown option: {arg}")))
            }
            _ => aliases.push(arg),
        }
    }
    watch.validate(&mut errors);
    if interactive && !options.help {
        if watch.enabled || options.json || flags.share || flags.require_match {
            errors.push(Error::input(
                "Do not combine TUI mode with --watch, --json, --share or --require-match.",
            ));
        } else if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
            errors.push(Error::input(
                "TUI mode requires an interactive terminal on stdin and stdout.",
            ));
        }
    }
    if query.filter.mine && query.filter.user.is_some() {
        errors.push(Error::input("Do not combine --mine with --user."));
    }
    if command == "inspect" && !options.help && aliases.len() != 1 {
        errors.push(Error::input("inspect requires exactly one SSH alias."));
    }
    query.inspect = command == "inspect";
    if command == "ps" || query.inspect {
        query.jobs = flags.ps.jobs(&mut errors);
    }
    if flags.share && options.json {
        errors.push(Error::input("Do not combine --share with --json."));
    }
    if !aliases.is_empty() && !query.scope.groups.is_empty() {
        errors.push(Error::input("Do not combine --group with SSH aliases."));
    }
    if let Some(code) = options.validate_scope(command, &aliases, &query.scope.groups, &mut errors)
    {
        return code;
    }
    if options.help {
        let help = match command {
            _ if shortcut => tui::HELP,
            "inspect" => inspect::HELP,
            "devices" => devices::HELP,
            "free" => free::HELP,
            "ps" => ps::HELP,
            _ => HELP,
        };
        println!(
            "{}",
            help.replace(
                "{watch_help}",
                &format!(
                    "  --tui             Open interactive monitoring (Ctrl+P commands, q quit)\n{}",
                    watch::HELP
                )
            )
            .replace("{filter_help}", &crate::filters::help(command))
        );
        return ExitCode::SUCCESS;
    }
    let disabled = |mode| {
        flags
            .disabled(command, &query, mode)
            .map(|error| output::failure(command, options.json, 1, &[error]))
    };
    let display = |status: &Status| report(command, &options, status, &flags, &aliases);
    let result = Client::monitoring().and_then(|mode| {
        if let Some(code) = disabled(mode) {
            return Ok(code);
        }
        if interactive {
            tui::run(
                command,
                aliases.clone(),
                query.clone(),
                &flags,
                options.no_color,
                mode,
            )
        } else if watch.enabled {
            watch.run(
                aliases.clone(),
                query.clone(),
                options.json,
                disabled,
                display,
            )
        } else {
            let status = Client::start()?.status_with(&aliases, query.clone())?;
            Ok(disabled(status.monitoring()).unwrap_or_else(|| display(&status)))
        }
    });
    match result {
        Ok(code) => code,
        Err(ref e) if let Some(code) = options.mismatch(command, e) => code,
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

#[derive(Default)]
struct ReportFlags {
    ps: ps::Flags,
    require_match: bool,
    by_user: bool,
    by_group: bool,
    share: bool,
}

impl ReportFlags {
    fn disabled(
        &self,
        command: &str,
        query: &StatusOptions,
        monitoring: Monitoring,
    ) -> Option<Error> {
        let f = &query.filter;
        let gpu = matches!(command, "free" | "devices" | "ps")
            || self.by_user
            || f.mine
            || f.user.is_some()
            || f.vendor.is_some()
            || matches!(
                query.jobs,
                Jobs::List {
                    full_command: true,
                    ..
                }
            );
        let error = if gpu && !monitoring.gpu() {
            monitoring.require_gpu()
        } else if self.ps.sort.as_deref() == Some("cpu") {
            monitoring.require_cpu()
        } else {
            return None;
        }
        .err()?;
        Some(Error::disabled(error))
    }
}

fn report(
    command: &str,
    options: &Options,
    status: &Status,
    flags: &ReportFlags,
    aliases: &[String],
) -> ExitCode {
    let mut errors = Error::removed(status);
    let mut usable = if command == "ps" {
        status.servers.is_empty() && errors.is_empty()
    } else {
        status.has_free_evidence
    };
    for row in &status.servers {
        errors.extend(connection_error(row));
        let diagnostics = if matches!(command, "devices" | "inspect") {
            status.device_diagnostics(&row.alias)
        } else {
            &row.diagnostics
        };
        let failures = diagnostics.iter().filter(|d| {
            d.code.is_failure()
                || (matches!(command, "inspect" | "ps")
                    && d.code == fleetop_core::model::Cause::Incomplete)
        });
        usable |= match command {
            "ps" => row.jobs.is_some() || !row.rules.is_empty(),
            "status" | "inspect" => row.error.is_none(),
            _ => {
                row.error.is_none()
                    && (failures.clone().next().is_none() || !row.devices.is_empty())
            }
        };
        for diagnostic in failures {
            errors.push(Error {
                code: if command == "ps" {
                    "process_error"
                } else {
                    "vendor_error"
                },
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
        "ps" => status
            .servers
            .iter()
            .all(|s| s.jobs.as_ref().is_none_or(Vec::is_empty) && s.rules.is_empty()),
        _ => status.servers.is_empty(),
    };
    let (outcome, code) = if errors.is_empty() {
        ("success", if flags.require_match && empty { 5 } else { 0 })
    } else if !usable {
        ("error", 1)
    } else {
        ("partial", 3)
    };
    if let Some(mut servers) = free {
        if !aliases.is_empty() {
            servers.sort_by_key(|s| aliases.iter().position(|alias| alias == s.alias));
        }
        free::report(options, &servers, flags.share, outcome, &errors);
    } else if command == "inspect" {
        inspect::report(options, status, outcome, &errors);
    } else if command == "devices" {
        devices::report(options, status, outcome, &errors);
    } else if command == "ps" {
        flags.ps.report(options, status, usable, outcome, &errors);
    } else if options.json {
        let mut data = serde_json::json!({"servers": status.servers, "summary": status.summary});
        if flags.by_user {
            data["users"] = serde_json::json!(status.users);
        }
        if flags.by_group {
            data["groups"] = serde_json::json!(status.groups);
        }
        output::report(
            "status",
            outcome,
            monitored_data(status.monitoring(), data),
            &errors,
        );
    } else {
        render(options, status);
        if flags.by_group {
            for (name, counts) in &status.groups {
                render_summary(
                    &format!("{}: ", name.replace(char::is_control, " ")),
                    counts,
                );
            }
        }
        if flags.by_user {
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

fn monitored_data(mode: Monitoring, mut data: serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    let fields: &[&str] = match mode {
        Monitoring::Both => return data,
        Monitoring::GpuOnly => &["cpu", "cpu_percent", "load", "cores"],
        Monitoring::CpuOnly => &["devices", "jobs", "rules", "processes", "diagnostics"],
    };
    let strip = |row: &mut Value| {
        if let Some(object) = row.as_object_mut() {
            for key in fields {
                object.remove(*key);
            }
        }
    };
    strip(&mut data);
    if let Some(history) = data.get_mut("history") {
        strip(history);
    }
    for key in ["servers", "jobs"] {
        if let Some(rows) = data.get_mut(key).and_then(Value::as_array_mut) {
            rows.iter_mut().for_each(strip);
        }
    }
    if !mode.gpu() {
        if let Some(summary) = data.get_mut("summary").and_then(Value::as_object_mut) {
            summary.remove("vendors");
        }
        if let Some(groups) = data.get_mut("groups").and_then(Value::as_object_mut) {
            for totals in groups.values_mut().filter_map(Value::as_object_mut) {
                totals.remove("vendors");
            }
        }
    }
    data
}

#[test]
fn json_omits_disabled_fields_without_removing_missing_enabled_readings() {
    use serde_json::json;
    let status = json!({
        "servers":[{"cpu_percent":null, "memory":{}, "devices":[], "diagnostics":[]}],
        "summary":{"online":1, "vendors":{}}, "groups":{"Lab":{"online":1,"vendors":{}}}
    });
    assert_eq!(
        monitored_data(Monitoring::CpuOnly, status),
        json!({
            "servers":[{"cpu_percent":null, "memory":{}}],
            "summary":{"online":1}, "groups":{"Lab":{"online":1}}
        })
    );
    let inspect = json!({"load":null,"cores":null,"cpu_percent":null,"memory":{},"uptime_seconds":7,
        "jobs":[{"pid":11,"cpu_percent":null}],"history":{"cpu_percent":[],"devices":[]}});
    assert_eq!(
        monitored_data(Monitoring::GpuOnly, inspect),
        json!({"memory":{},"uptime_seconds":7,
        "jobs":[{"pid":11}],"history":{"devices":[]}})
    );
}

#[test]
fn disabled_queries_reject_explicit_requirements_but_allow_plain_search_and_inspect() {
    use fleetop_core::daemon::Monitoring::{CpuOnly, GpuOnly};
    let mut query = StatusOptions::default();
    query.filter.search = Some("train".into());
    let mut flags = ReportFlags::default();
    assert!(flags.disabled("status", &query, CpuOnly).is_none());
    assert!(flags.disabled("inspect", &query, CpuOnly).is_none());
    for command in ["devices", "free", "ps"] {
        assert!(flags.disabled(command, &query, CpuOnly).is_some());
    }
    query.filter.mine = true;
    assert!(flags.disabled("status", &query, CpuOnly).is_some());
    query.filter.mine = false;
    flags.by_user = true;
    assert!(flags.disabled("status", &query, CpuOnly).is_some());
    flags.ps.sort = Some("cpu".into());
    assert!(flags.disabled("ps", &query, GpuOnly).is_some());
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

fn connection_error(row: &Server) -> Option<Error> {
    let message = row.error.as_ref()?;
    let mut message = format!("{}: {message}", row.alias);
    let code = if row.state == State::Unreachable {
        message.push(' ');
        message.push_str(&retry_label(row.retry_in_seconds));
        "unreachable"
    } else {
        "timeout"
    };
    Some(Error {
        code,
        message,
        alias: Some(row.alias.clone()),
        vendor: None,
    })
}

fn retry_label(seconds: Option<u64>) -> String {
    match seconds {
        Some(0) => "Retrying".into(),
        Some(seconds) => format!("Retry in {seconds}s"),
        None => "Retries exhausted".into(),
    }
}

fn render(options: &Options, status: &Status) {
    let mib = |n: Option<u64>| n.map_or_else(|| "—".into(), |n| n.to_string());
    let rows: Vec<_> = status
        .servers
        .iter()
        .map(|s| {
            let state = match s.state {
                State::Online => "Online".into(),
                State::Connecting => "Connecting".into(),
                State::NeverSampled => "Never sampled".into(),
                State::Stale => "Stale".into(),
                State::Unreachable => retry_label(s.retry_in_seconds),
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
                Some(state),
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
            if status.monitoring().cpu() { "CPU" } else { "" },
            "RAM used/total MiB",
            if status.monitoring().gpu() {
                "Accelerators"
            } else {
                ""
            },
        ],
        rows.iter().map(|r| r.each_ref().map(Option::as_deref)),
    );
    render_summary("", &status.summary);
}

fn render_summary(prefix: &str, summary: &fleetop_core::summary::Totals) {
    output::line(format_args!(
        "{prefix}{} online, {} unreachable",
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
