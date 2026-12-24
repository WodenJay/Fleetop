use std::process::ExitCode;

const HELP: &str = "Fleetop terminal client

Usage: fleetop [OPTIONS] [COMMAND]

Commands:
  help       Show this guide

Global options:
  -h, --help     Show help
  -V, --version  Print the Fleetop version (use alone)

Run fleetop <command> --help for command details.";

const HELP_COMMAND: &str = "List Fleetop commands and global options without starting monitoring.

Usage: fleetop help [OPTIONS]

Options:
  -h, --help  Show how to use this command

Examples:
  fleetop help
  fleetop help --help";

fn main() -> ExitCode {
    let mut help_command = false;
    let mut version = false;
    let mut help = false;
    let mut errors = Vec::new();
    for arg in std::env::args_os().skip(1) {
        match arg.to_str() {
            Some("--version" | "-V") => version = true,
            Some("--help" | "-h") => help = true,
            Some("help") if !help_command => help_command = true,
            _ => errors.push(format!("Unexpected argument: {arg:?}")),
        }
    }
    if (help || help_command) && version {
        errors.push("Use help and --version separately.".into());
    }
    if !errors.is_empty() {
        eprintln!("{}\nRun fleetop --help for usage.", errors.join("\n"));
        return ExitCode::from(2);
    }
    if version {
        println!("fleetop {}", fleetop_core::VERSION);
    } else if help_command && help {
        println!("{HELP_COMMAND}");
    } else {
        println!("{HELP}");
    }
    ExitCode::SUCCESS
}
