use crate::{
    Options,
    output::{self, Error},
};
use fleetop_core::daemon::{Job, Jobs, RuleStatus, Status};
use fleetop_core::model::Cause;
use serde::Serialize;
use std::process::ExitCode;

#[derive(Serialize)]
struct Row<'a> {
    alias: &'a str,
    #[serde(flatten)]
    job: &'a Job,
}

pub const HELP: &str = "List jobs using accelerators, one row per server and PID.

Usage: fleetop ps [OPTIONS] [ALIAS...]

Arguments:
  ALIAS...          SSH aliases (default: all unhidden servers)

Options:
{watch_help}
{filter_help}
  --group NAME      Select an original group; repeat for a union, no aliases
  --pinned          Restrict the selection to pinned servers
  --fresh           Wait for a sample completed after this request
  --timeout SEC     Maximum wait across servers, positive seconds (default: 15)
                    Both options apply to the first round of a watch.
  --all             Include and mark ignored jobs without changing counts
  --ignored         List rule IDs and current status instead of jobs;
                    incompatible with --all and --sort. Only running matches
                    can show arguments with --full-command. Vendor filters
                    require a running match on that vendor.
  --sort FIELD      Ascending: user, pid, device (default), command
                    Descending: memory, cpu, runtime
  --full-command    Reveal available arguments, which may contain secrets
  --require-match   Exit 5 instead of 0 when no jobs or rules match
  --json            Print complete results as JSON
  --wide            Show untruncated values without changing disclosure
  --no-color        Disable terminal color (also set NO_COLOR)
  -h, --help        Show this guide

Starts monitoring all unhidden servers. Reuses live samples up to 3 seconds old.
Explicit hidden aliases are monitored temporarily. By default, ignored jobs
and command arguments are omitted, including in JSON and watches. Missing
readings appear as an em dash or null.

Examples:
  fleetop ps train eval --wide
  fleetop ps --watch --count 3 --json";

#[derive(Default)]
pub struct Flags {
    all: bool,
    ignored: bool,
    full_command: bool,
    sort: Option<String>,
}

impl Flags {
    pub fn flag(
        &mut self,
        arg: &str,
        args: &mut std::iter::Peekable<std::vec::IntoIter<String>>,
        errors: &mut Vec<Error>,
    ) -> bool {
        match arg {
            "--ignored" => self.ignored = true,
            "--all" => self.all = true,
            "--full-command" => self.full_command = true,
            "--sort" => {
                let value = args.next_if(|v| !v.starts_with('-')).unwrap_or_default();
                if !matches!(
                    value.as_str(),
                    "user" | "pid" | "device" | "memory" | "cpu" | "runtime" | "command"
                ) {
                    errors.push(Error::input(
                        "--sort requires user, pid, device, memory, cpu, runtime or command.",
                    ));
                } else if self.sort.replace(value).is_some() {
                    errors.push(Error::input("Use --sort only once."));
                }
            }
            _ => return false,
        }
        true
    }

    pub fn jobs(&self, errors: &mut Vec<Error>) -> Jobs {
        if self.ignored {
            if self.all || self.sort.is_some() {
                errors.push(Error::input(
                    "Do not combine --ignored with --all or --sort.",
                ));
            }
            return Jobs::Rules {
                full_command: self.full_command,
            };
        }
        Jobs::List {
            all: self.all,
            full_command: self.full_command,
        }
    }

    pub fn report(&self, options: &Options, status: &Status, require_match: bool) -> ExitCode {
        let mut jobs = vec![];
        let mut errors = Error::removed(status);
        let mut servers = vec![];
        let mut usable = status.servers.is_empty() && errors.is_empty();
        for server in &status.servers {
            errors.extend(crate::query::connection_error(server));
            for diagnostic in server
                .diagnostics
                .iter()
                .filter(|d| d.code.is_failure() || d.code == Cause::Incomplete)
            {
                errors.push(Error {
                    code: "process_error",
                    alias: Some(server.alias.clone()),
                    vendor: Some(diagnostic.vendor),
                    message: format!("{}: {}", server.alias, diagnostic.message()),
                });
            }
            usable |= server.jobs.is_some();
            if options.json {
                servers.push(serde_json::json!({
                    "alias": server.alias, "state": server.state,
                    "last_sample_at": server.last_sample_at, "stale": server.stale,
                    "retries_exhausted": server.retries_exhausted,
                    "retry_in_seconds": server.retry_in_seconds,
                    "processes": server.process_visibility(), "diagnostics": server.diagnostics,
                }));
            }
            for job in server.jobs.iter().flatten() {
                jobs.push(Row {
                    alias: &server.alias,
                    job,
                });
            }
        }
        self.sort(&mut jobs);
        let rules: Vec<_> = status.servers.iter().flat_map(|s| &s.rules).collect();
        usable |= !rules.is_empty();
        let (outcome, code) = if errors.is_empty() {
            (
                "success",
                if require_match && jobs.is_empty() && rules.is_empty() {
                    5
                } else {
                    0
                },
            )
        } else if usable {
            ("partial", 3)
        } else {
            ("error", 1)
        };
        if options.json {
            output::report(
                "ps",
                outcome,
                if self.ignored {
                    serde_json::json!({"rules": rules, "servers": servers})
                } else {
                    serde_json::json!({"jobs": usable.then_some(&jobs), "servers": servers})
                },
                &errors,
            );
        } else {
            if self.ignored {
                output::table(
                    options,
                    [
                        "Server",
                        "Rule ID",
                        "User",
                        "Program",
                        "Status",
                        "Live command",
                    ],
                    rules.iter().map(|rule| {
                        let state = match rule.status {
                            RuleStatus::Running => "Running",
                            RuleStatus::NotRunning => "Not running",
                            RuleStatus::Unknown => "Unknown",
                        };
                        [
                            Some(rule.alias.as_str()),
                            Some(&rule.id),
                            Some(&rule.user),
                            Some(&rule.program),
                            Some(state),
                            rule.command.as_deref(),
                        ]
                    }),
                );
            } else {
                self.render(options, &jobs);
            }
            for error in errors {
                eprintln!("{}", error.message);
            }
        }
        ExitCode::from(code)
    }

    pub(super) fn render_server(options: &Options, server: &fleetop_core::daemon::Server) {
        let mut rows: Vec<_> = server
            .jobs
            .iter()
            .flatten()
            .map(|job| Row {
                alias: &server.alias,
                job,
            })
            .collect();
        let flags = Self {
            full_command: rows.iter().any(|r| r.job.command.is_some()),
            ..Default::default()
        };
        flags.sort(&mut rows);
        flags.render(options, &rows);
    }

    fn sort(&self, jobs: &mut [Row<'_>]) {
        jobs.sort_by(|left, right| {
            let (a, b) = (left.job, right.job);
            let order = match self.sort.as_deref() {
                Some("user") => a.user.cmp(&b.user),
                Some("pid") => a.pid.cmp(&b.pid),
                Some("memory") => b.memory_mib.cmp(&a.memory_mib),
                Some("cpu") => b
                    .cpu_percent
                    .partial_cmp(&a.cpu_percent)
                    .unwrap_or(std::cmp::Ordering::Equal),
                Some("runtime") => b.runtime_seconds.cmp(&a.runtime_seconds),
                Some("command") => command(a).cmp(&command(b)),
                _ => a
                    .devices
                    .iter()
                    .map(device_key)
                    .cmp(b.devices.iter().map(device_key)),
            };
            order
                .then_with(|| a.pid.cmp(&b.pid))
                .then_with(|| left.alias.cmp(right.alias))
        });
    }

    fn render(&self, options: &Options, jobs: &[Row<'_>]) {
        let rows: Vec<_> = jobs
            .iter()
            .map(|row| {
                let job = row.job;
                let devices = job
                    .devices
                    .iter()
                    .map(|d| {
                        format!(
                            "{}:{}",
                            d.vendor.device_label(&d.id),
                            d.memory_mib.map_or_else(|| "—".into(), |n| n.to_string())
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                [
                    Some(row.alias.to_owned()),
                    job.user.clone(),
                    Some(job.pid.to_string()),
                    Some(devices),
                    job.memory_mib.map(|n| n.to_string()),
                    job.cpu_percent.map(|n| format!("{n}%")),
                    job.runtime_seconds.map(|n| n.to_string()),
                    if job.ignored == Some(true) {
                        Some(format!("[ignored] {}", command(job).unwrap_or("—")))
                    } else {
                        command(job).map(str::to_owned)
                    },
                ]
            })
            .collect();
        output::table(
            options,
            [
                "Server",
                "User",
                "PID",
                "Devices MiB",
                "Total MiB",
                "CPU",
                "Age s",
                if self.full_command {
                    "Command"
                } else {
                    "Program"
                },
            ],
            rows.iter().map(|r| r.each_ref().map(Option::as_deref)),
        );
    }
}

fn command(job: &Job) -> Option<&str> {
    job.command.as_deref().or(job.program.as_deref())
}

fn device_key(
    device: &fleetop_core::daemon::JobDevice,
) -> (fleetop_core::model::Vendor, Option<u32>, &str) {
    (device.vendor, device.id.parse().ok(), &device.id)
}
