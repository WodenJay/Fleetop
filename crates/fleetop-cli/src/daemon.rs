use crate::{
    Options,
    output::{self, Error},
};
use fleetop_core::daemon::Client;
use std::process::ExitCode;

const HELP: &str = "Manage background monitoring.

Usage: fleetop daemon [OPTIONS] <COMMAND>

Commands:
  start   Start monitoring all unhidden servers or reuse the running daemon
  stop    Stop monitoring and close all dashboards and watches
  restart Replace the daemon and reconnect open dashboards and watches
  status  Check whether monitoring is running without starting it

Options:
  -h, --help  Show this guide
  --json      Print results as JSON

Examples:
  fleetop daemon start
  fleetop daemon status --json";

pub fn usage(options: Options) -> ExitCode {
    if options.help {
        output::line(
            "Show monitoring traffic sent and received across all servers since the last reset.
Counts compressed data where available and excludes SSH overhead.
Does not start monitoring or resume paused streams.

Usage: fleetop usage [OPTIONS]

Options:
  --json      Print the total in bytes as JSON
  -h, --help  Show this guide

Examples:
  fleetop usage
  fleetop usage --json",
        );
    } else {
        match fleetop_core::daemon::NetworkUsage::load() {
            Ok(total) if options.json => output::report("usage", "success", total, &[]),
            Ok(total) => output::line(total),
            Err(_) => {
                return output::failure(
                    "usage",
                    options.json,
                    1,
                    &[Error {
                        code: "usage_unavailable",
                        ..Error::input("Could not read saved network usage.")
                    }],
                );
            }
        }
    }
    ExitCode::SUCCESS
}

const START: &str = "Start monitoring all unhidden SSH aliases or reuse the running daemon.
Monitoring continues after the terminal closes.

Usage: fleetop daemon start [OPTIONS]

Options:
  --json      Print results as JSON
  -h, --help  Show this guide

Examples:
  fleetop daemon start";

const STOP: &str = "Stop background monitoring and close all dashboards and watches.
Settings and alerts are kept for the next run.

Usage: fleetop daemon stop [OPTIONS]

Options:
  --json      Print results as JSON
  -h, --help  Show this guide

Examples:
  fleetop daemon stop";

const RESTART: &str = "Restart background monitoring or start it if stopped.
Open dashboards and watches reconnect. Sample history and retries start over.

Usage: fleetop daemon restart [OPTIONS]

Options:
  --json      Print results as JSON
  -h, --help  Show this guide

Examples:
  fleetop daemon restart";

const STATUS: &str = "Check background monitoring, client and server counts without starting it.
The client count includes this request.

Usage: fleetop daemon status [OPTIONS]

Options:
  --json      Print results as JSON
  -h, --help  Show this guide

Examples:
  fleetop daemon status --json";

pub fn run(mut options: Options, args: Vec<String>, mut errors: Vec<Error>) -> ExitCode {
    let mut command = "daemon";
    let mut help = HELP;
    for arg in args {
        if options.flag(&arg) {
            continue;
        }
        match (command, arg.as_str()) {
            ("daemon", "start") => {
                command = "daemon start";
                help = START;
            }
            ("daemon", "stop") => {
                command = "daemon stop";
                help = STOP;
            }
            ("daemon", "restart") => {
                command = "daemon restart";
                help = RESTART;
            }
            ("daemon", "status") => {
                command = "daemon status";
                help = STATUS;
            }
            _ => errors.push(Error::input(format!("Unexpected argument: {arg}"))),
        }
    }
    if !errors.is_empty() {
        return output::failure(command, options.json, 2, &errors);
    }
    if options.help || command == "daemon" {
        println!("{help}");
        return ExitCode::SUCCESS;
    }
    let result = if command == "daemon start" {
        Client::start().map(Some)
    } else {
        Client::connect()
    };
    // Never replay a restart that may already have stopped the old daemon.
    let result = match result {
        Err(ref e) if let Some(code) = options.mismatch(command, e) => return code,
        Ok(client) if command == "daemon restart" => {
            drop(client);
            Client::restart().map(Some)
        }
        Ok(Some(client)) if command == "daemon stop" => client.shutdown().map(|()| None),
        result => result,
    };
    let mut connection = None;
    let info = match result.and_then(|client| {
        connection = client;
        connection.as_mut().map(Client::info).transpose()
    }) {
        Ok(info) => info,
        Err(e) => {
            return output::failure(
                command,
                options.json,
                1,
                &[Error {
                    code: "daemon_error",
                    message: e.to_string(),
                    alias: None,
                    vendor: None,
                }],
            );
        }
    };
    if options.json {
        if let Some(info) = info {
            output::report(command, "success", info, &[]);
        } else {
            output::report(
                command,
                "success",
                serde_json::json!({"running":false}),
                &[],
            );
        }
    } else if let Some(i) = info {
        println!(
            "Running: Fleetop {} (PID {})\nUptime: {} s\nClients: {}\nServers: {} monitored, {} connected, {} reconnecting",
            i.version, i.pid, i.uptime_seconds, i.clients, i.monitored, i.connected, i.reconnecting
        );
    } else {
        println!("Stopped.");
    }
    ExitCode::SUCCESS
}
