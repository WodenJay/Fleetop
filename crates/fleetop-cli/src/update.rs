use crate::{
    Options,
    output::{self, Error},
};
use fleetop_core::daemon::{
    Client,
    update::{Action, Phase, Status},
};
use std::process::ExitCode;

const HELP: &str = "Check for or install a verified update for all installed Fleetop components.

Usage: fleetop update [OPTIONS]

Options:
  --check     Only check availability; do not download or install
  --json      Print the result as JSON
  -h, --help  Show this guide

Even --check starts monitoring all unhidden servers if the daemon is stopped.
Installing an update restarts the daemon and reopens the desktop if it was open.
Short commands finish first; watches reconnect automatically.

Examples:
  fleetop update --check --json
  fleetop update";

pub fn run(mut options: Options, args: Vec<String>, mut errors: Vec<Error>) -> ExitCode {
    let mut check = false;
    for arg in args {
        if arg == "--check" && !check {
            check = true;
        } else if !options.flag(&arg) {
            errors.push(Error::input(format!("Unexpected argument: {arg}")));
        }
    }
    if !errors.is_empty() {
        return output::failure("update", options.json, 2, &errors);
    }
    if options.help {
        output::line(HELP);
        return ExitCode::SUCCESS;
    }
    match request(check) {
        Ok(status) => {
            if options.json {
                output::report("update", "success", status, &[]);
            } else if let Some(version) = status.version {
                if check {
                    output::line(format!("Fleetop {version} is available."));
                } else {
                    output::line(format!(
                        "Fleetop {version} verified. Fleetop will restart automatically after active commands finish."
                    ));
                }
            } else {
                output::line("Fleetop is up to date.");
            }
            ExitCode::SUCCESS
        }
        Err(message) => output::failure(
            "update",
            options.json,
            1,
            &[Error {
                code: "update_failed",
                message,
                alias: None,
                vendor: None,
            }],
        ),
    }
}

fn request(check: bool) -> Result<Status, String> {
    let disconnected = |_| "Could not reach the Fleetop daemon. Try again.".to_owned();
    let mut client = Client::start().map_err(disconnected)?;
    let mut action = if check { Action::Check } else { Action::Stage };
    loop {
        let status = client.update(action).map_err(disconnected)?;
        if let Some(error) = status.error {
            return Err(error);
        }
        if check && status.version.is_some() {
            return Ok(Status {
                phase: Phase::Available,
                version: status.version,
                notes: status.notes,
                ..Default::default()
            });
        }
        if matches!(status.phase, Phase::Current | Phase::Staged) {
            return Ok(status);
        }
        if !status.busy() {
            return Err("Update interrupted. Try again.".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
        action = Action::Status;
    }
}
