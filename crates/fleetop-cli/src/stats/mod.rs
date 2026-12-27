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

Usage: fleetop stats [fleet | leaderboard | monitoring] [OPTIONS]
       fleetop stats --reset [--yes] | --open-folder

Options:
  --period NAME      today, yesterday, week, last-week, month, last-month,
                     year, last-year or all (local time; weeks start Monday)
  --from DATE --to DATE  Inclusive local dates (YYYY-MM-DD) instead of --period
  --offset N         Shift by N periods, e.g. -1 for the previous period
  --server ALIAS     Filter by SSH alias, including removed servers
  --group NAME       Filter by group at the time of sampling
  --model NAME       Filter by accelerator model (except monitoring)
  --user LOGIN       Show one person's activity or filter the leaderboard
  --free-cards N     Minimum free cards per server for fleet availability
  --sort COLUMN      name, hours (card time), time, days, peak, exclusive, shared
                     Fleet also: occupancy, idle, unknown, efficiency
                     Monitoring: name, bytes, upload, download, time, coverage, breaks
  --ascending        Sort smallest first (default for names)
  --descending       Sort largest first (default for numbers)
  --devices          Show individual cards under each server
  --daily            Include daily activity for each resource
  --hourly           Show hourly server CPU readings (fleet)
  --csv              Export the selected report as CSV to stdout
  --json             Print results as JSON
  --wide             Show full table values
  --open-folder      Open the folder containing saved statistics
  --reset            Permanently clear all statistics and monitoring traffic
  --yes              Confirm --reset (required with --json or in scripts)
  -h, --help         Show this guide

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
        })
    } else if open {
        stats::open_folder().map(|()| {
            if options.json {
                output::report("stats", "success", serde_json::json!({"opened": true}), &[]);
            }
        })
    } else {
        query(&options, view, flags)
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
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

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn query(options: &Options, view: View, mut flags: BTreeMap<String, String>) -> io::Result<()> {
    let period = match (
        flags.remove("--period").as_deref(),
        flags.remove("--from"),
        flags.remove("--to"),
    ) {
        (None, Some(from), Some(to)) => {
            if stats::day_start(&from).map_err(|e| invalid(&e))?
                > stats::day_start(&to).map_err(|e| invalid(&e))?
            {
                return Err(invalid("--from must not be after --to."));
            }
            Period::Custom { from, to }
        }
        (name, None, None) => match name.unwrap_or("month") {
            "today" => Period::Today,
            "yesterday" => Period::Yesterday,
            "week" => Period::Week,
            "last-week" => Period::LastWeek,
            "month" => Period::Month,
            "last-month" => Period::LastMonth,
            "year" => Period::Year,
            "last-year" => Period::LastYear,
            "all" => Period::All,
            _ => return Err(invalid("Unknown period. See fleetop stats --help.")),
        },
        _ => return Err(invalid("Use --from and --to together without --period.")),
    };
    let offset = flags
        .remove("--offset")
        .as_deref()
        .unwrap_or("0")
        .parse()
        .map_err(|_| invalid("--offset needs an integer."))?;
    if period == Period::All && offset != 0 {
        return Err(invalid("Cannot shift --period all."));
    }
    if view != View::Fleet && flags.contains_key("--hourly") {
        return Err(invalid("Use --hourly with fleet."));
    }
    if view != View::Fleet && flags.contains_key("--free-cards") {
        return Err(invalid("Use --free-cards with fleet."));
    }
    if matches!(view, View::Fleet | View::Monitoring) && flags.contains_key("--user") {
        return Err(invalid(
            "Use --user with personal statistics or leaderboard.",
        ));
    }
    if view == View::Monitoring && flags.contains_key("--model") {
        return Err(invalid("Monitoring has no model filter."));
    }
    if matches!(view, View::Monitoring | View::Leaderboard) && flags.contains_key("--devices") {
        return Err(invalid("Use --devices with personal or fleet statistics."));
    }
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
            .ok_or_else(|| invalid("--free-cards needs a positive integer."))?,
    };
    let sort = flags
        .get("--sort")
        .map(String::as_str)
        .unwrap_or(if view == View::Monitoring {
            "bytes"
        } else {
            "hours"
        });
    let column = match (view, sort) {
        (_, "name") => Column::Name,
        (_, "time") => Column::Time,
        (View::Monitoring, "bytes") => Column::Usage,
        (View::Monitoring, "upload") => Column::Upload,
        (View::Monitoring, "download") => Column::Download,
        (View::Monitoring, "coverage") => Column::Coverage,
        (View::Monitoring, "breaks") => Column::Breaks,
        (View::Monitoring, _) => {
            return Err(invalid(
                "Invalid monitoring sort column. See fleetop stats --help.",
            ));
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
            return Err(invalid(
                "Invalid sort column for this report. See fleetop stats --help.",
            ));
        }
    };
    if flags.contains_key("--ascending") && flags.contains_key("--descending") {
        return Err(invalid("Choose either --ascending or --descending."));
    }
    if let Some(mut client) = Client::connect()? {
        client.sync_stats()?;
    }
    let mut report = stats::query(&query)?;
    let ascending = flags.contains_key("--ascending")
        || (sort == "name" && !flags.contains_key("--descending"));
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
    if options.json {
        output::report("stats", "success", report, &[]);
    } else if flags.contains_key("--csv") {
        output::line(report.csv().trim_end_matches('\n'));
    } else {
        display::show(options, &query, &report, &flags);
    }
    Ok(())
}
