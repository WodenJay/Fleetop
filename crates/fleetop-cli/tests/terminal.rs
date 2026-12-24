use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_fleetop"));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    command
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn help_command_describes_its_own_usage() {
    assert_eq!(run(&["help"]).stdout, run(&[]).stdout);
    let long = run(&["help", "--help"]);
    let short = run(&["help", "-h"]);
    assert!(long.status.success() && short.status.success());
    assert_eq!(long.stdout, short.stdout);
    let text = String::from_utf8(long.stdout).unwrap();
    for entry in ["Usage: fleetop help", "Options:", "Examples:"] {
        assert!(text.contains(entry), "missing {entry}");
    }
}

#[test]
fn invalid_input_reports_every_problem_even_with_a_global_flag() {
    let result = run(&["--version", "bogus", "--wrong", "--other"]);
    assert_eq!(result.status.code(), Some(2));
    assert!(result.stdout.is_empty());
    let errors = String::from_utf8(result.stderr).unwrap();
    for arg in ["bogus", "--wrong", "--other"] {
        assert!(errors.contains(arg), "{errors}");
    }
}

#[test]
fn version_matches_the_workspace_release() {
    for flag in ["-V", "--version"] {
        let version = run(&[flag]);
        assert!(version.status.success());
        assert!(version.stderr.is_empty());
        assert_eq!(
            version.stdout,
            concat!("fleetop ", env!("CARGO_PKG_VERSION"), "\n").as_bytes()
        );
    }
}

#[test]
fn no_arguments_and_both_help_flags_show_the_same_terminal_guide() {
    let guide = run(&[]);
    assert!(guide.status.success());
    assert!(guide.stderr.is_empty());
    let text = std::str::from_utf8(&guide.stdout).unwrap();
    for entry in [
        "Usage: fleetop",
        "Commands:",
        "Global options:",
        "--version",
        "fleetop <command> --help",
    ] {
        assert!(text.contains(entry), "missing {entry}");
    }
    for flag in ["-h", "--help"] {
        let help = run(&[flag]);
        assert!(help.status.success());
        assert!(help.stderr.is_empty());
        assert_eq!(help.stdout, guide.stdout);
    }
}
