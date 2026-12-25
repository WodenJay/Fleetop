use crate::{
    Options,
    output::{self, Error},
};
use fleetop_core::daemon::{
    Client, Component,
    update::{Action, Phase, Status, UpdateMode},
};
use std::{
    env,
    io::{self, BufRead, IsTerminal, Write},
    process::{Command, ExitCode},
};

const HELP: &str = "Check for or install a verified update for the Fleetop CLI and shared daemon.

Usage: fleetop update [--check | --auto on|off] [OPTIONS]

Options:
  --check        Only check availability; do not download or install
  --auto on|off  Set automatic CLI updates (default: on), independently of the desktop
  --json         Print the result as JSON
  -h, --help     Show this guide

If the daemon is stopped, this command starts monitoring all unhidden servers.
Without --check or --auto, install after active commands finish. The daemon restarts
and compatible watches reconnect. The desktop stays open and is not updated.
Automatic installation waits for 5 minutes with no desktop or commands open.
Cargo installations cannot self-update. Use cargo install fleetop-cli --locked --force.

Examples:
  fleetop update --auto off
  fleetop update --check --json
  fleetop update";

pub fn run(mut options: Options, args: Vec<String>, mut errors: Vec<Error>) -> ExitCode {
    let mut check = false;
    let mut auto = None;
    let mut args = args.into_iter().peekable();
    while let Some(arg) = args.next() {
        if arg == "--check" && !check {
            check = true;
        } else if arg == "--auto" {
            let value = args
                .next_if(|arg| !arg.starts_with('-'))
                .unwrap_or_default();
            if !matches!(value.as_str(), "on" | "off") {
                errors.push(Error::input("--auto requires on or off."));
            }
            if auto.replace(value).is_some() {
                errors.push(Error::input("Use --auto only once."));
            }
        } else if !options.flag(&arg) {
            errors.push(Error::input(format!("Unexpected argument: {arg}")));
        }
    }
    if check && auto.is_some() {
        errors.push(Error::input("Do not combine --check with --auto."));
    }
    if !errors.is_empty() {
        return output::failure("update", options.json, 2, &errors);
    }
    if options.help {
        output::line(HELP);
        return ExitCode::SUCCESS;
    }
    let action = match auto.as_deref() {
        Some("on") => Action::SetMode(UpdateMode::Automatic),
        Some(_) => Action::SetMode(UpdateMode::Manual),
        None if check => Action::Check,
        None => Action::Stage,
    };
    match request(action) {
        Ok(status) => {
            if options.json {
                output::report("update", "success", status, &[]);
            } else if let Some(value) = auto {
                output::line(format!("Automatic CLI updates are {value}."));
            } else if let Some(version) = status.version {
                if check {
                    output::line(format!("Fleetop CLI {version} is available."));
                } else {
                    output::line(format!(
                        "Fleetop CLI {version} verified. The daemon will restart after active commands finish."
                    ));
                }
            } else {
                output::line("Fleetop CLI is up to date.");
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

fn request(mut action: Action) -> Result<Status, String> {
    let disconnected = |_| "Could not reach the Fleetop daemon. Try again.".to_owned();
    let mut client = Client::start_for_update().map_err(disconnected)?;
    let check = action == Action::Check;
    loop {
        let status = client
            .update(Component::Cli, action)
            .map_err(disconnected)?;
        if let Some(error) = status.error {
            return Err(error);
        }
        if matches!(action, Action::SetMode(_)) {
            return Ok(status);
        }
        if check && status.version.is_some() {
            return Ok(Status {
                phase: Phase::Available,
                mode: status.mode,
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

fn confirm(
    version: &str,
    interactive: bool,
    mut input: impl BufRead,
    mut output: impl Write,
) -> io::Result<bool> {
    let versions = format!(
        "Fleetop CLI {} is incompatible with daemon {version}.",
        fleetop_core::VERSION
    );
    if !interactive {
        return Err(io::Error::other(format!(
            "{versions} Run fleetop update and try again."
        )));
    }
    writeln!(output, "{versions}")?;
    write!(output, "Update CLI now? [Y/n] ")?;
    output.flush()?;
    let mut answer = String::new();
    Ok(input.read_line(&mut answer)? != 0
        && matches!(
            answer.trim().to_ascii_lowercase().as_str(),
            "" | "y" | "yes"
        ))
}

const RETRIED: &str = "FLEETOP_CLI_UPDATE_RETRIED";

pub fn mismatch(command: &str, json: bool, version: &str) -> ExitCode {
    let interactive = !json
        && env::var_os(RETRIED).is_none()
        && io::stdin().is_terminal()
        && io::stdout().is_terminal()
        && io::stderr().is_terminal();
    match confirm(
        version,
        interactive,
        io::stdin().lock(),
        io::stderr().lock(),
    ) {
        Ok(true) => (),
        Ok(false) => return ExitCode::FAILURE,
        Err(e) => {
            return output::failure(
                command,
                json,
                1,
                &[Error {
                    code: "daemon_error",
                    ..Error::input(e.to_string())
                }],
            );
        }
    }
    match update_and_rerun() {
        Ok(code) => code,
        Err(message) => output::failure(
            command,
            false,
            1,
            &[Error {
                code: "update_failed",
                ..Error::input(message)
            }],
        ),
    }
}

fn updated_cli() -> Result<std::path::PathBuf, String> {
    if let Some(path) = fleetop_core::daemon::update::newer_cli().map_err(|e| e.to_string())? {
        return Ok(path);
    }
    let status = request(Action::Stage)?;
    let Some(version) = status.version.filter(|_| status.phase == Phase::Staged) else {
        return Err(
            "No compatible CLI update is available. Check for a newer Fleetop release.".into(),
        );
    };
    // The installer waits for command connections, including the staging request, to close.
    fleetop_core::daemon::update::wait_for_cli(&version).map_err(|e| e.to_string())
}

fn update_and_rerun() -> Result<ExitCode, String> {
    let mut command = Command::new(updated_cli()?);
    command.args(env::args_os().skip(1)).env(RETRIED, "1");
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(command.exec().to_string())
    }
    #[cfg(windows)]
    {
        let status = command.status().map_err(|e| e.to_string())?;
        Ok(ExitCode::from(status.code().unwrap_or(1) as u8))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn noninteractive_mismatch_reports_both_versions_and_manual_recovery_without_prompting() {
        let mut input = b"yes\n".as_slice();
        let mut output = Vec::new();
        let message = super::confirm("99.0.0", false, &mut input, &mut output)
            .unwrap_err()
            .to_string();
        assert!(message.contains(fleetop_core::VERSION) && message.contains("99.0.0"));
        assert!(message.contains("fleetop update"));
        assert!(output.is_empty());
        assert_eq!(input, b"yes\n");
    }

    #[test]
    fn update_prompt_defaults_to_yes_only_on_an_explicit_answer() {
        for (input, accepted) in [
            ("\n", true),
            ("Y\n", true),
            ("yes\r\n", true),
            ("n\n", false),
            ("", false),
            ("other\n", false),
        ] {
            let mut output = Vec::new();
            assert_eq!(
                super::confirm("99.0.0", true, input.as_bytes(), &mut output).unwrap(),
                accepted
            );
            assert!(output.ends_with(b"Update CLI now? [Y/n] "));
        }
    }
}
