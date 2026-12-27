mod alert;
mod daemon;
mod filters;
mod hosts;
mod organize;
mod output;
mod query;
mod reconnect;
mod rules;
mod stats;
mod update;

use fleetop_core::daemon::{Client, incompatible};
use output::Error;
use std::process::ExitCode;

const HELP: &str = "Fleetop terminal client

Usage: fleetop [OPTIONS] [COMMAND]

Commands:
  gui        Open or activate the Fleetop desktop
  update     Check, install or configure CLI and shared daemon updates
  daemon     Start, restart or check background monitoring
  stats      Explore personal, fleet, leaderboard and monitoring statistics
  tui        Open the interactive live dashboard
  status     Show live server and accelerator usage
  inspect    Show one server's system, accelerators, jobs and recent trends
  reconnect  Retry failed SSH connections
  devices    List accelerators, users and hardware readings
  free       List confirmed free accelerators
  alert      List, add or remove availability alerts
  ps         List jobs using accelerators
  ignore     Ignore an exact command selected by live PID
  unignore   Remove a saved rule by ID
  hosts      List configured SSH aliases, including hidden servers
  group      List and organize server groups
  note       Read, set or clear a server note
  hide       Exclude SSH aliases from ordinary monitoring
  unhide     Restore SSH aliases to ordinary monitoring
  rename     Set or clear a display name
  pin        Pin servers to the top of the dashboard
  unpin      Restore servers to their original positions
  help       Show this guide

Global options:
  -h, --help     Show help
  -V, --version  Print the Fleetop version (use alone)
      --json     Print command results as JSON
      --wide     Show full table values without truncation
      --no-color Disable terminal color (also set NO_COLOR)

Run fleetop <command> --help for command details.";

const HELP_COMMAND: &str = "List Fleetop commands and global options without starting monitoring.

Usage: fleetop help [OPTIONS]

Options:
  -h, --help  Show how to use this command

Examples:
  fleetop help
  fleetop help --help";

#[derive(Default)]
struct Options {
    json: bool,
    wide: bool,
    no_color: bool,
    help: bool,
    activity: Option<Client>,
}

impl Options {
    // Keep short commands visible to the installer through their last write,
    // without starting monitoring for offline commands.
    fn preflight(&mut self, command: &str, errors: &[Error]) -> Option<ExitCode> {
        if !errors.is_empty() {
            return None;
        }
        let result = if command == "ignore" {
            Client::start().map(Some)
        } else {
            Client::connect()
        };
        match result {
            Ok(client) => self.activity = client,
            Err(e) => return self.mismatch(command, &e),
        }
        None
    }

    fn require_gpu(&self, command: &str) -> Option<ExitCode> {
        let error = match Client::monitoring() {
            Ok(mode) => Error::disabled(mode.require_gpu().err()?),
            Err(ref e) if let Some(code) = self.mismatch(command, e) => return Some(code),
            Err(e) => Error {
                code: "settings_read",
                ..Error::input(e.to_string())
            },
        };
        Some(output::failure(command, self.json, 1, &[error]))
    }

    fn mismatch(&self, command: &str, error: &std::io::Error) -> Option<ExitCode> {
        incompatible(error).map(|version| update::mismatch(command, self.json, version))
    }

    fn validate_scope(
        &self,
        command: &str,
        aliases: &[String],
        groups: &[String],
        errors: &mut Vec<Error>,
    ) -> Option<ExitCode> {
        if !self.help && (!aliases.is_empty() || !groups.is_empty()) {
            match Client::inventory() {
                Ok((inventory, settings)) => {
                    hosts::validate_groups(groups, &settings, errors);
                    for alias in aliases {
                        if !inventory.contains(alias)
                            || (command == "reconnect" && settings.hidden.contains(alias))
                        {
                            errors.push(Error {
                                code: "unknown_alias",
                                vendor: None,
                                alias: Some(alias.clone()),
                                message: format!(
                                    "Unknown SSH alias or unavailable for {command}: {alias}"
                                ),
                            });
                        }
                    }
                }
                Err(e) => {
                    if errors.is_empty()
                        && let Some(code) = self.mismatch(command, &e)
                    {
                        return Some(code);
                    }
                    let code = if errors.is_empty() { 1 } else { 2 };
                    errors.push(Error {
                        code: "settings_read",
                        vendor: None,
                        message: e.to_string(),
                        alias: None,
                    });
                    return Some(output::failure(command, self.json, code, errors));
                }
            }
        }
        (!errors.is_empty()).then(|| output::failure(command, self.json, 2, errors))
    }

    fn flag(&mut self, arg: &str) -> bool {
        match arg {
            "--json" => self.json = true,
            "--wide" => self.wide = true,
            "--no-color" => self.no_color = true,
            "-h" | "--help" => self.help = true,
            _ => return false,
        }
        true
    }
}

fn main() -> ExitCode {
    fleetop_core::daemon::entry(fleetop_core::daemon::Component::Cli);
    let mut options = Options::default();
    let mut version = false;
    let mut command = None;
    let mut errors = vec![];
    let mut args = vec![];
    for arg in std::env::args_os().skip(1) {
        match arg.into_string() {
            Ok(arg) if command.is_some() => args.push(arg),
            Ok(arg) if options.flag(&arg) => (),
            Ok(arg) if matches!(arg.as_str(), "-V" | "--version") => version = true,
            Ok(arg) if !arg.starts_with('-') => command = Some(arg),
            Ok(arg) => errors.push(Error::input(format!("Unexpected argument: {arg}"))),
            Err(arg) => errors.push(Error::input(format!("Invalid argument: {arg:?}"))),
        }
    }
    let command = command.as_deref().unwrap_or("");
    if version
        && (options.help || options.json || options.wide || options.no_color || !command.is_empty())
    {
        errors.push(Error::input("Use --version alone."));
    }
    match command {
        "update" => return update::run(options, args, errors),
        "reconnect" => return reconnect::run(options, args, errors),
        "tui" | "status" | "inspect" | "devices" | "free" | "ps" => {
            return query::run(command, options, args, errors);
        }
        "ignore" | "unignore" => return rules::run(command, options, args, errors),
        "daemon" => return daemon::run(options, args, errors),
        "group" => return organize::group::run(options, args, errors),
        "hosts" => return hosts::run(options, args, errors),
        "alert" => return alert::run(options, args, errors),
        "note" => return organize::note::run(options, args, errors),
        "hide" | "unhide" => return organize::visibility::run(command, options, args, errors),
        "rename" | "pin" | "unpin" => return organize::run(command, options, args, errors),
        "stats" => return stats::run(options, args, errors),
        "" | "help" | "gui" => (),
        _ => errors.push(Error::input(format!("Unknown command: {command}"))),
    }
    for arg in args {
        if !options.flag(&arg) {
            errors.push(Error::input(format!("Unexpected argument: {arg}")));
        }
    }
    if !errors.is_empty() {
        return output::failure(command, options.json, 2, &errors);
    }
    if command == "gui" {
        if options.help {
            println!(
                "Open or activate the Fleetop desktop.\n\nUsage: fleetop gui [OPTIONS]\n\nRun the desktop app once after downloading or moving it.\n\nOptions:\n  --json      Print results as JSON\n  -h, --help  Show this guide\n\nExamples:\n  fleetop gui"
            );
        } else if let Some(code) = options.preflight(command, &errors) {
            return code;
        } else if let Err(error) = fleetop_core::daemon::open_gui() {
            return output::failure(
                command,
                options.json,
                1,
                &[Error {
                    code: "gui_unavailable",
                    message: error.to_string(),
                    alias: None,
                    vendor: None,
                }],
            );
        } else if options.json {
            output::report(
                command,
                "success",
                serde_json::json!({"requested":true}),
                &[],
            );
        }
    } else if version {
        println!("fleetop {}", fleetop_core::VERSION);
    } else if command == "help" && options.help {
        println!("{HELP_COMMAND}");
    } else {
        println!("{HELP}");
    }
    ExitCode::SUCCESS
}
