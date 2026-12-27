mod display;

use crate::{
    Options,
    output::{self, Error},
};
use fleetop_core::{
    daemon::Client,
    stats::{self, Column, Period, Query, Row, View},
};
use std::{
    collections::BTreeMap,
    io::{self, IsTerminal, Write},
    process::ExitCode,
};

const HELP: &str = "Explore saved statistics. Defaults to your activity this month.
Reading statistics syncs pending samples if monitoring is already running.
If sync is still pending after 1.5 seconds, the report is partial (exit 3).

Usage: fleetop stats [fleet | leaderboard | monitoring] [OPTIONS]
       fleetop stats --reset [--yes]
       fleetop stats --open-folder

Options:
  --period NAME      today, yesterday, week, last-week, month, last-month,
                     year, last-year or all (local time; weeks start Monday)
  --from DATE --to DATE  Inclusive local dates (YYYY-MM-DD) instead of --period
  --offset N         Shift by N whole periods or custom ranges (default 0).
                     Use -1 for the previous period. Cannot shift --period all.
  --server ALIAS     Filter by SSH alias, including removed servers
  --group NAME       Filter by group at the time of sampling
  --model NAME       Filter by accelerator model (except monitoring)
  --user LOGIN       Select a login for personal statistics or leaderboard only
  --free-cards N     Minimum free cards per server (fleet only; positive, default 1)
  --sort COLUMN      name, hours (card time), time, days, peak, exclusive, shared
                     Fleet also: occupancy, idle, unknown, efficiency
                     Monitoring: name, bytes, upload, download, time, coverage, breaks
                     Defaults to bytes for monitoring and hours otherwise.
  --ascending        Sort smallest first (default for names)
  --descending       Sort largest first (default for numbers)
  --devices          Show cards under each server (personal or fleet only)
  --daily            Include daily activity for each resource
  --hourly           Show hourly server CPU readings (fleet only)
  --csv              Export the selected report as CSV to stdout
  --json             Print results as JSON
  --wide             Show full table values
  --open-folder      Open the folder containing saved statistics
  --reset            Permanently clear all statistics and monitoring traffic
  --yes              Confirm --reset (required with --json or in scripts)
  -h, --help         Show this guide

Select 1 to 36,600 days. The start after any shift cannot be in the future.
Choose either --csv or --json. The --devices, --daily, --hourly and --wide
flags affect terminal output only, not CSV or JSON.
Use --reset or --open-folder alone, without report options.

Examples:
  fleetop stats --period year
  fleetop stats --user lee --server train --devices --daily
  fleetop stats fleet --model H100 --free-cards 2
  fleetop stats leaderboard --sort days --group Lab
  fleetop stats monitoring --from 2026-01-01 --to 2026-01-31 --csv > traffic.csv
  fleetop stats --reset";

fn confirm() -> io::Result<bool> {
    let mut prompt = io::stderr().lock();
    write!(
        prompt,
        "Permanently delete all statistics and monitoring traffic for all servers? [y/N] "
    )?;
    prompt.flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    Ok(matches!(
        answer.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

pub fn run(mut options: Options, args: Vec<String>, mut errors: Vec<Error>) -> ExitCode {
    let mut flags = BTreeMap::new();
    let mut view = View::Me;
    let mut args = args.into_iter().peekable();
    while let Some(arg) = args.next() {
        let value = match arg.as_str() {
            _ if options.flag(&arg) => continue,
            "fleet" | "leaderboard" | "monitoring" if view == View::Me => {
                view = match arg.as_str() {
                    "fleet" => View::Fleet,
                    "leaderboard" => View::Leaderboard,
                    _ => View::Monitoring,
                };
                continue;
            }
            "--yes" | "--reset" | "--open-folder" | "--csv" | "--ascending" | "--descending"
            | "--devices" | "--daily" | "--hourly" => String::new(),
            "--period" | "--from" | "--to" | "--offset" | "--server" | "--group" | "--model"
            | "--user" | "--free-cards" | "--sort" => {
                let Some(value) = args
                    .next_if(|s| {
                        !s.starts_with('-') || (arg == "--offset" && s.parse::<i32>().is_ok())
                    })
                    .filter(|s| !s.trim().is_empty())
                else {
                    errors.push(Error::input(format!("{arg} needs a value.")));
                    continue;
                };
                value
            }
            _ => {
                errors.push(Error::input(format!("Unexpected argument: {arg}")));
                continue;
            }
        };
        if flags.insert(arg.clone(), value).is_some() {
            errors.push(Error::input(format!("Use {arg} only once.")));
        }
    }
    let reset = flags.remove("--reset").is_some();
    let yes = flags.remove("--yes").is_some();
    let open = flags.remove("--open-folder").is_some();
    if (reset || open) && (view != View::Me || !flags.is_empty() || (reset && open)) {
        errors.push(Error::input(
            "Use --reset or --open-folder without a report.",
        ));
    }
    if options.json && flags.contains_key("--csv") {
        errors.push(Error::input("Choose either --csv or --json."));
    }
    if yes && !reset {
        errors.push(Error::input("Use --yes with --reset."));
    }
    if reset
        && !yes
        && !options.help
        && (options.json || !io::stdin().is_terminal() || !io::stderr().is_terminal())
    {
        errors.push(Error::input(
            "Use --reset --yes to confirm without a prompt.",
        ));
    }
    if view != View::Fleet && flags.contains_key("--hourly") {
        errors.push(Error::input("Use --hourly with fleet."));
    }
    if view != View::Fleet && flags.contains_key("--free-cards") {
        errors.push(Error::input("Use --free-cards with fleet."));
    }
    if matches!(view, View::Fleet | View::Monitoring) && flags.contains_key("--user") {
        errors.push(Error::input(
            "Use --user with personal statistics or leaderboard.",
        ));
    }
    if view == View::Monitoring && flags.contains_key("--model") {
        errors.push(Error::input("Monitoring does not support --model."));
    }
    if matches!(view, View::Monitoring | View::Leaderboard) && flags.contains_key("--devices") {
        errors.push(Error::input(
            "Use --devices with personal or fleet statistics.",
        ));
    }
    let report_query = parse_query(view, &mut flags, &mut errors);
    let column = sort_column(view, &flags, &mut errors);
    if !errors.is_empty() {
        return output::failure("stats", options.json, 2, &errors);
    }
    if options.help {
        output::line(HELP);
        return ExitCode::SUCCESS;
    }
    if reset && !yes && !confirm().unwrap_or(false) {
        eprintln!("Statistics unchanged.");
        return ExitCode::FAILURE;
    }
    let result = if reset {
        stats::reset().map(|()| {
            if options.json {
                output::report("stats", "success", serde_json::json!({"reset": true}), &[]);
            } else {
                output::line("All statistics and monitoring traffic cleared.");
            }
            ExitCode::SUCCESS
        })
    } else if open {
        stats::open_folder().map(|()| {
            if options.json {
                output::report("stats", "success", serde_json::json!({"opened": true}), &[]);
            }
            ExitCode::SUCCESS
        })
    } else {
        query(&options, report_query, column, &flags)
    };
    match result {
        Ok(code) => code,
        Err(ref e) if let Some(code) = options.mismatch("stats", e) => code,
        Err(e) if e.kind() == io::ErrorKind::InvalidInput => {
            output::failure("stats", options.json, 2, &[Error::input(e.to_string())])
        }
        Err(e) => output::failure(
            "stats",
            options.json,
            1,
            &[Error {
                code: "stats_unavailable",
                ..Error::input(e.to_string())
            }],
        ),
    }
}

fn parse_query(view: View, flags: &mut BTreeMap<String, String>, errors: &mut Vec<Error>) -> Query {
    let prior_errors = errors.len();
    let name = flags.remove("--period");
    let mut period = match name.as_deref().unwrap_or("month") {
        "today" => Period::Today,
        "yesterday" => Period::Yesterday,
        "week" => Period::Week,
        "last-week" => Period::LastWeek,
        "month" => Period::Month,
        "last-month" => Period::LastMonth,
        "year" => Period::Year,
        "last-year" => Period::LastYear,
        "all" => Period::All,
        _ => {
            errors.push(Error::input("Unknown --period. See fleetop stats --help."));
            Period::Month
        }
    };
    for flag in ["--from", "--to"] {
        if let Some(date) = flags.get(flag)
            && let Err(message) = stats::day_start(date)
        {
            errors.push(Error::input(format!("{flag}: {message}")));
        }
    }
    match (flags.remove("--from"), flags.remove("--to")) {
        (Some(from), Some(to)) if name.is_none() => period = Period::Custom { from, to },
        (None, None) => {}
        _ => errors.push(Error::input(
            "Use --from and --to together without --period.",
        )),
    }
    let offset = flags
        .remove("--offset")
        .as_deref()
        .unwrap_or("0")
        .parse()
        .unwrap_or_else(|_| {
            errors.push(Error::input("--offset needs an integer."));
            0
        });
    if period == Period::All && offset != 0 {
        errors.push(Error::input("Cannot shift --period all."));
    }
    let valid_period_args = errors.len() == prior_errors;
    let query = Query {
        view,
        period,
        offset,
        server: flags.remove("--server"),
        group: flags.remove("--group"),
        model: flags.remove("--model"),
        user: flags.remove("--user"),
        free_cards: flags
            .remove("--free-cards")
            .as_deref()
            .unwrap_or("1")
            .parse()
            .ok()
            .filter(|n| *n > 0)
            .unwrap_or_else(|| {
                errors.push(Error::input("--free-cards needs a positive integer."));
                1
            }),
    };
    if valid_period_args && let Err(message) = query.validate_period() {
        errors.push(Error::input(message));
    }
    query
}

fn sort_column(view: View, flags: &BTreeMap<String, String>, errors: &mut Vec<Error>) -> Column {
    if flags.contains_key("--ascending") && flags.contains_key("--descending") {
        errors.push(Error::input("Choose either --ascending or --descending."));
    }
    let sort = flags
        .get("--sort")
        .map(String::as_str)
        .unwrap_or(if view == View::Monitoring {
            "bytes"
        } else {
            "hours"
        });
    match (view, sort) {
        (_, "name") => Column::Name,
        (_, "time") => Column::Time,
        (View::Monitoring, "bytes") => Column::Usage,
        (View::Monitoring, "upload") => Column::Upload,
        (View::Monitoring, "download") => Column::Download,
        (View::Monitoring, "coverage") => Column::Coverage,
        (View::Monitoring, "breaks") => Column::Breaks,
        (View::Monitoring, _) => {
            errors.push(Error::input(
                "Invalid monitoring --sort column. See fleetop stats --help.",
            ));
            Column::Usage
        }
        (View::Fleet, "occupancy") => Column::Occupancy,
        (View::Fleet, "idle") => Column::Idle,
        (View::Fleet, "unknown") => Column::Unknown,
        (View::Fleet, "efficiency") => Column::Efficiency,
        (_, "hours") => Column::Usage,
        (_, "days") => Column::Days,
        (_, "peak") => Column::Peak,
        (_, "shared") => Column::Shared,
        (_, "exclusive") => Column::Exclusive,
        _ => {
            errors.push(Error::input(
                "Invalid --sort column for this report. See fleetop stats --help.",
            ));
            Column::Usage
        }
    }
}

fn query(
    options: &Options,
    query: Query,
    column: Column,
    flags: &BTreeMap<String, String>,
) -> io::Result<ExitCode> {
    let view = query.view;
    let mut errors = Vec::new();
    if let Some(mut client) = Client::connect()? {
        for alias in client.sync_stats()? {
            if query.server.as_ref().is_none_or(|name| *name == alias) {
                errors.push(Error {
                    code: "sync_pending",
                    message: format!(
                        "{alias}: History sync pending. Run stats again for updated results."
                    ),
                    alias: Some(alias),
                    vendor: None,
                });
            }
        }
    }
    let mut report = stats::query(&query)?;
    let ascending = flags.contains_key("--ascending")
        || (column.default_ascending() && !flags.contains_key("--descending"));
    let order = |a: &Row, b: &Row| {
        if ascending {
            column.compare(view, a, b)
        } else {
            column.compare(view, b, a)
        }
    };
    for rows in [&mut report.servers, &mut report.models, &mut report.users] {
        rows.sort_by(order);
        for row in rows {
            row.devices.sort_by(order);
        }
    }
    let (status, code) = if errors.is_empty() {
        ("success", 0)
    } else {
        ("partial", 3)
    };
    if options.json {
        output::report("stats", status, report, &errors);
    } else {
        for error in errors {
            eprintln!("{}", error.message);
        }
        if flags.contains_key("--csv") {
            output::line(report.csv().trim_end_matches('\n'));
        } else {
            display::show(options, &query, &report, flags);
        }
    }
    Ok(ExitCode::from(code))
}
