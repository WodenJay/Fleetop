use crate::{
    Options,
    output::{self, Error},
};
use fleetop_core::daemon::NetworkUsage;
use std::{
    io::{self, IsTerminal, Write},
    process::ExitCode,
};

const HELP: &str =
    "Show monitoring traffic sent and received across all servers since the last reset.
Counts compressed data where available and excludes SSH overhead.
Neither reading nor resetting starts monitoring or resumes paused streams.

Usage: fleetop usage [OPTIONS]

Options:
  --reset     Clear the total for all servers after confirmation
  --yes       Confirm --reset without prompting (required with --json or in scripts)
  --json      Print the total in bytes as JSON
  -h, --help  Show this guide

Examples:
  fleetop usage
  fleetop usage --reset
  fleetop usage --reset --yes --json";

fn confirm() -> io::Result<bool> {
    let mut prompt = io::stderr().lock();
    write!(prompt, "Reset network usage for all servers? [y/N] ")?;
    prompt.flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    Ok(matches!(
        answer.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

pub fn run(mut options: Options, args: Vec<String>, mut errors: Vec<Error>) -> ExitCode {
    let mut reset = false;
    let mut yes = false;
    for arg in args {
        match arg.as_str() {
            "--reset" => reset = true,
            "--yes" => yes = true,
            _ if options.flag(&arg) => (),
            _ => errors.push(Error::input(format!("Unexpected argument: {arg}"))),
        }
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
        return output::failure("usage", options.json, 2, &errors);
    }
    if options.help {
        output::line(HELP);
        return ExitCode::SUCCESS;
    }
    if reset && !yes && !confirm().unwrap_or(false) {
        eprintln!("Network usage unchanged.");
        return ExitCode::FAILURE;
    }
    let result = if reset {
        NetworkUsage::reset()
    } else {
        NetworkUsage::load()
    };
    match result {
        Ok(total) if options.json => output::report("usage", "success", total, &[]),
        Ok(total) => output::line(total),
        Err(_) => {
            let message = if reset {
                "Could not reset network usage."
            } else {
                "Could not read saved network usage."
            };
            return output::failure(
                "usage",
                options.json,
                1,
                &[Error {
                    code: "usage_unavailable",
                    ..Error::input(message)
                }],
            );
        }
    }
    ExitCode::SUCCESS
}
