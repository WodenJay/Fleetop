use super::devices::{self, value};
use crate::{
    Options,
    output::{self, Error, line},
};
use fleetop_core::daemon::{HistoryPoint, State, Status};
use serde_json::json;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

pub(super) const HELP: &str = "Show one server's system, accelerators, jobs and note.

Usage: fleetop inspect [OPTIONS] <ALIAS>

Arguments:
  ALIAS             Exactly one SSH alias, including hidden servers

Options:
{watch_help}
  --fresh           Wait for a completed sample after this request
  --timeout SEC     Maximum wait in positive seconds (default: 15)
                    Both options apply to the first round of a watch.
  --history         Add available trends from the last 60 seconds without waiting
  --full-command    Reveal available arguments, which may contain secrets
  --json            Print complete results as JSON
  --wide            Show full table values and sensors without revealing arguments
  --no-color        Disable terminal color (also set NO_COLOR)
  -h, --help        Show this guide

Starts monitoring all unhidden servers. Hidden targets are monitored only
for this request. Reuses connected samples up to 15 seconds old. Ignored jobs
are omitted. Missing readings appear as an em dash or null. A trailing +
marks partial memory attribution.

Examples:
  fleetop inspect train --history
  fleetop inspect train --watch --count 3 --json";

pub(super) fn report(options: &Options, status: &Status, outcome: &str, errors: &[Error]) {
    let Some((s, info)) = status.servers.first().zip(status.inspection.as_ref()) else {
        if options.json {
            output::report("inspect", outcome, (), errors);
        }
        return;
    };
    if options.json {
        let mut data = json!({
            "cores":info.cores, "load":info.load, "uptime_seconds":info.uptime_seconds,
            "logged_in":info.logged_in, "note":info.note, "note_updated_at":info.note_updated_at,
            "alias":s.alias, "state":s.state, "last_sample_at":s.last_sample_at,
            "age_seconds":s.age_seconds, "stale":s.stale, "retry_in_seconds":s.retry_in_seconds,
            "retries_exhausted":s.retries_exhausted, "cpu_percent":s.cpu_percent, "memory":s.memory,
            "devices":s.error.is_none().then(|| devices::rows(status)), "jobs":s.jobs,
            "processes":s.process_visibility(), "diagnostics":status.device_diagnostics(&s.alias),
        });
        if let Some(history) = &info.history {
            data["history"] = json!(history);
        }
        output::report(
            "inspect",
            outcome,
            super::monitored_data(status.monitoring(), data),
            errors,
        );
        return;
    }
    let state = match s.state {
        State::Online => "Online",
        State::Connecting => "Connecting",
        State::NeverSampled => "Never sampled",
        State::Stale => "Stale",
        State::Unreachable => "Unreachable",
    };
    line(format_args!(
        "{} · {state}",
        s.alias.replace(char::is_control, " ")
    ));
    match &s.last_sample_at {
        Some(at) => {
            let label = if s.stale {
                "Stale last success"
            } else {
                "Last sample"
            };
            line(format_args!(
                "{label}: {at} ({}s ago)",
                value(s.age_seconds.map(|age| format!("{age:.1}")))
            ));
        }
        None => line("No successful sample"),
    }
    if s.error.is_none() {
        line("\nSystem");
        if status.monitoring().cpu() {
            line(format_args!(
                "CPU: {}%   Cores: {}   Load: {}   Uptime: {}s",
                value(s.cpu_percent),
                value(info.cores),
                value(info.load),
                value(info.uptime_seconds)
            ));
        } else {
            line(format_args!("Uptime: {}s", value(info.uptime_seconds)));
        }
        line(format_args!(
            "Memory: {}/{} MiB used",
            value(s.memory.used_mib),
            value(s.memory.total_mib)
        ));
        let users = info.logged_in.as_ref().map(|users| {
            if users.is_empty() {
                "none".to_owned()
            } else {
                users.join(", ").replace(char::is_control, " ")
            }
        });
        line(format_args!("Logged in: {}", value(users)));
    }
    if s.error.is_none() && status.monitoring().gpu() {
        line("\nAccelerators");
        if s.devices.is_empty() {
            line(if errors.iter().any(|e| e.vendor.is_some()) {
                "—"
            } else {
                "None"
            });
        } else {
            let rows = devices::rows(status);
            devices::render(options, &rows);
            let usage: Vec<_> = rows.iter().map(devices::Row::attribution).collect();
            output::table(
                options,
                ["Device", "User memory, oldest job", "Unattributed MiB"],
                usage.iter().map(|r| r.each_ref().map(Option::as_deref)),
            );
        }
        line(format_args!("\nProcesses · {}", s.process_visibility()));
        match &s.jobs {
            None => line("—"),
            Some(jobs) if jobs.is_empty() => line("No visible jobs"),
            Some(_) => super::ps::Flags::render_server(options, s, status.monitoring().cpu()),
        }
    }
    line("\nNote");
    if let Some(text) = &info.note {
        line(format_args!(
            "Updated {}",
            value(info.note_updated_at.as_ref())
        ));
        line(text.replace(|c: char| c.is_control() && c != '\n', " "));
    } else {
        line("No note");
    }
    if let Some(history) = &info.history {
        let now = OffsetDateTime::now_utc();
        let mut rows = vec![];
        if status.monitoring().cpu() {
            rows.push(["CPU %".to_owned(), trend(now, &history.cpu_percent)]);
        }
        for d in history.devices.iter().filter(|_| status.monitoring().gpu()) {
            let label = format!("{} {}", d.vendor.label(), d.physical);
            rows.push([
                format!("{label} util %"),
                trend(now, &d.utilization_percent),
            ]);
            rows.push([format!("{label} mem %"), trend(now, &d.memory_percent)]);
        }
        if rows.is_empty() {
            return;
        }
        line("\nHistory · last 60s · low ▁ to high █ · — missing");
        output::table(
            options,
            ["Reading", "Oldest → newest"],
            rows.iter().map(|r| r.each_ref().map(|s| Some(s.as_str()))),
        );
    }
}

fn trend(now: OffsetDateTime, points: &[HistoryPoint]) -> String {
    let mut text = String::new();
    let mut previous = None;
    for point in points {
        let Ok(at) = OffsetDateTime::parse(&point.timestamp, &Rfc3339) else {
            continue;
        };
        let age = (now - at).whole_seconds().clamp(0, 59);
        if let Some(last) = previous {
            for _ in age + 1..last {
                text.push(' ');
            }
        }
        text.push(point.value.map_or('—', |v| {
            ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'][(v * 0.07).round().min(7.) as usize]
        }));
        previous = Some(age);
    }
    if text.is_empty() {
        return "—".into();
    }
    text
}
