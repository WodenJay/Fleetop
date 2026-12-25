#[cfg(windows)]
use std::{
    env,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
};
use std::{io, process::Command};

pub fn clipboard(alias: &str) -> io::Result<String> {
    if alias.is_empty() || alias.chars().any(char::is_control) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid SSH alias",
        ));
    }
    if !alias.starts_with('-')
        && alias
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Ok(format!("ssh {alias}"));
    }
    #[cfg(windows)]
    {
        // cmd and PowerShell disagree about quoting, expansion and escapes.
        // For shell metacharacters, pass only numbers through either parser.
        if alias
            .chars()
            .all(|c| c.is_alphanumeric() || " ._@:-".contains(c))
        {
            return Ok(format!("ssh -- \"{alias}\""));
        }
        let units = windows_ssh_args(alias)
            .encode_utf16()
            .map(|u| u.to_string())
            .collect::<Vec<_>>()
            .join(",");
        Ok(format!(
            r#"powershell -NoProfile -Command "Start-Process -Wait -NoNewWindow ssh.exe -ArgumentList (-join [char[]]({units}))""#
        ))
    }
    #[cfg(unix)]
    Ok(format!("ssh -- '{}'", alias.replace('\'', "'\\''")))
}

#[cfg(windows)]
fn windows_ssh_args(alias: &str) -> String {
    format!("-- {}", crate::process::quote_arg(alias))
}

#[cfg(windows)]
fn console(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(program);
    // A tray-launched GUI has NUL for all three streams. Let the new console supply its own.
    command
        .creation_flags(windows_sys::Win32::System::Threading::CREATE_NEW_CONSOLE)
        .inherit_handles(false);
    command
}

#[cfg(windows)]
fn terminal(shell: impl AsRef<std::ffi::OsStr>, alias: &str) -> Command {
    let mut command = console(shell);
    command
        .env("FLEETOP_SSH_ARGS", windows_ssh_args(alias))
        .args([
            "-NoExit",
            "-Command",
            "Start-Process -Wait -NoNewWindow ssh.exe -ArgumentList $env:FLEETOP_SSH_ARGS",
        ]);
    command
}

#[cfg(target_os = "macos")]
fn terminal(command_line: &str) -> Command {
    let mut command = Command::new("osascript");
    command.args([
        "-e",
        r#"on run argv
        tell application "Terminal"
            activate
            do script (item 1 of argv)
        end tell
    end run"#,
        command_line,
    ]);
    command
}

#[cfg(all(unix, not(target_os = "macos")))]
fn terminal(alias: &str) -> Command {
    let mut command = Command::new("xdg-terminal-exec");
    command.args(["--", "ssh", "--", alias]);
    command
}

#[cfg(windows)]
fn pwsh_candidates(path: &std::ffi::OsStr) -> impl Iterator<Item = PathBuf> {
    env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .flat_map(|dir| {
            // Windows Terminal picks a profile by executable path. Its Store
            // PowerShell profile uses the package alias, not the generic one.
            [
                dir.join(r"Microsoft.PowerShell_8wekyb3d8bbwe\pwsh.exe"),
                dir.join("pwsh.exe"),
            ]
        })
}

#[cfg(windows)]
fn pwsh_on_path() -> Option<PathBuf> {
    pwsh_candidates(&env::var_os("PATH")?).find(|exe| {
        // PowerShell 6 also uses pwsh.exe. Probe without opening a console.
        exe.symlink_metadata().is_ok()
            && crate::process::spawn(
                Command::new(exe)
                    .creation_flags(0x08000000) // CREATE_NO_WINDOW
                    .arg("-Version")
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped())
                    .stdin(std::process::Stdio::null()),
            )
            .and_then(std::process::Child::wait_with_output)
            .is_ok_and(|out| out.status.success() && out.stdout.starts_with(b"PowerShell 7."))
    })
}

#[cfg(windows)]
fn open_with(
    alias: &str,
    path_shell: Option<&Path>,
    mut spawn: impl FnMut(Command) -> io::Result<()>,
) -> io::Result<()> {
    let program_files = env::var_os("ProgramFiles").unwrap_or_else(|| r"C:\Program Files".into());
    let default_pwsh = PathBuf::from(program_files).join(r"PowerShell\7\pwsh.exe");
    for shell in path_shell.into_iter().chain([default_pwsh.as_path()]) {
        if spawn(terminal(shell, alias)).is_ok() {
            return Ok(());
        }
    }
    let root = env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let legacy = PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    spawn(terminal(legacy, alias))
}

/// What `auto` opens, for the settings page.
pub const AUTO: &str = if cfg!(windows) {
    "Auto prefers PowerShell 7."
} else if cfg!(target_os = "macos") {
    "Auto opens Terminal.app."
} else {
    "Auto opens your default terminal."
};

#[cfg(windows)]
fn auto(alias: &str) -> io::Result<()> {
    open_with(alias, pwsh_on_path().as_deref(), launch)
}

#[cfg(unix)]
fn auto(alias: &str) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    let alias = &clipboard(alias)?;
    let child = async_process::Command::from(terminal(alias)).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    if matches!(&child, Err(e) if e.kind() == io::ErrorKind::NotFound) {
        return async_process::Command::new("x-terminal-emulator")
            .args(["-e", "ssh", "--", alias])
            .spawn()
            .map(drop);
    }
    child.map(drop)
}

const PLACEHOLDER: &str = "{ssh}";

/// Build a custom terminal command. `{ssh}` expands to `ssh -- <alias>` as
/// separate arguments, so no shell ever parses the alias.
pub fn custom(template: &str, alias: &str) -> Result<Command, String> {
    let words = shlex::split(template).ok_or("Unbalanced quotes or trailing backslash")?;
    if words
        .iter()
        .any(|w| w != PLACEHOLDER && w.contains(PLACEHOLDER))
    {
        return Err("{ssh} must be a separate argument".into());
    }
    if !words.iter().any(|w| w == PLACEHOLDER) {
        return Err("Add {ssh} where the ssh command goes".into());
    }
    // Windows Terminal splits its command line at `;` unless escaped.
    let windows_terminal = std::path::Path::new(&words[0])
        .file_stem()
        .is_some_and(|stem| stem.eq_ignore_ascii_case("wt"));
    let alias = if windows_terminal {
        alias.replace(';', r"\;")
    } else {
        alias.to_owned()
    };
    let mut args = words.into_iter().flat_map(|word| {
        if word == PLACEHOLDER {
            vec!["ssh".into(), "--".into(), alias.clone()]
        } else {
            vec![word]
        }
    });
    let program = args.next().unwrap_or_default();
    #[cfg(windows)]
    let mut command = console(program);
    #[cfg(unix)]
    let mut command = Command::new(program);
    command.args(args);
    Ok(command)
}

pub fn check(template: &str) -> Result<(), String> {
    custom(template, "host").map(drop)
}

fn launch(command: Command) -> io::Result<()> {
    let mut cmd = async_process::Command::from(command);
    #[cfg(windows)]
    return crate::process::spawn_async(&mut cmd).map(drop);
    #[cfg(unix)]
    cmd.spawn().map(drop)
}

/// Open the custom template when it is usable, otherwise the platform default.
pub fn open(alias: &str, template: Option<&str>) -> io::Result<()> {
    if crate::UI_SMOKE.get().is_some() {
        return Err(io::Error::other("Terminal disabled in UI smoke mode"));
    }
    match template.map(|template| custom(template, alias)) {
        Some(Ok(command)) => launch(command),
        _ => auto(alias),
    }
}

pub fn open_error(error: io::Error) -> &'static str {
    eprintln!("Cannot open terminal: {error}");
    match error.kind() {
        io::ErrorKind::NotFound => "Terminal not found. Check the command in Settings → Terminal.",
        io::ErrorKind::PermissionDenied => {
            "Permission denied. Check that you can run the terminal."
        }
        _ => "Could not open the terminal. Check Settings → Terminal.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_terminal_prompts_to_check_the_command() {
        let error = io::Error::new(io::ErrorKind::NotFound, "missing.exe (os error 2)");
        assert_eq!(
            open_error(error),
            "Terminal not found. Check the command in Settings → Terminal."
        );
    }

    #[test]
    fn custom_template_keeps_ssh_and_alias_as_separate_arguments() {
        let alias = "-o 'x';$(echo test)";
        let command = custom(r#"alacritty -T "My Host" -e {ssh}"#, alias).unwrap();
        assert_eq!(command.get_program(), "alacritty");
        let args = command.get_args().collect::<Vec<_>>();
        assert_eq!(args, ["-T", "My Host", "-e", "ssh", "--", alias]);
    }

    #[test]
    fn windows_terminal_keeps_semicolons_inside_the_alias() {
        let command = custom(r#""C:/Apps/WT.exe" {ssh}"#, "a;b").unwrap();
        assert_eq!(command.get_args().last().unwrap(), r"a\;b");
        let command = custom("alacritty -e {ssh}", "a;b").unwrap();
        assert_eq!(command.get_args().last().unwrap(), "a;b");
    }

    #[test]
    fn templates_need_a_standalone_placeholder_and_balanced_quotes() {
        for template in ["", "wt.exe", "kitty --cmd={ssh}", "alacritty -e \"{ssh}"] {
            assert!(check(template).is_err(), "{template}");
        }
        assert!(check("alacritty -e {ssh}").is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn only_spawn_errors_trigger_powershell_fallback() {
        let mut attempts = Vec::new();
        let path_shell = std::path::Path::new(r"D:\Tools\pwsh.exe");
        let result = open_with("gpu-2", Some(path_shell), |command| {
            attempts.push(command.get_program().to_owned());
            Err(io::ErrorKind::PermissionDenied.into())
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(attempts[0], path_shell.as_os_str());
        assert!(std::path::Path::new(&attempts[1]).ends_with(r"PowerShell\7\pwsh.exe"));
        assert!(
            std::path::Path::new(&attempts[2])
                .ends_with(r"System32\WindowsPowerShell\v1.0\powershell.exe")
        );
        let mut count = 0;
        open_with("gpu-2", Some(path_shell), |_| {
            count += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(count, 1);
    }

    #[cfg(windows)]
    #[test]
    fn store_powershell_uses_the_path_windows_terminal_matches() {
        let candidates = pwsh_candidates(r"relative;C:\WindowsApps".as_ref()).collect::<Vec<_>>();
        assert_eq!(
            candidates,
            [
                Path::new(r"C:\WindowsApps\Microsoft.PowerShell_8wekyb3d8bbwe\pwsh.exe"),
                Path::new(r"C:\WindowsApps\pwsh.exe"),
            ]
        );
    }

    #[cfg(windows)]
    #[test]
    fn new_console_uses_its_own_streams_when_the_gui_has_null_stdio() {
        use std::process::Stdio;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

        let mut command = console("powershell.exe");
        command
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .args([
                "-NoProfile",
                "-Command",
                "if ([Console]::IsInputRedirected -or [Console]::IsOutputRedirected -or [Console]::IsErrorRedirected) { exit 1 }",
            ]);
        let status = crate::process::spawn(&mut command).unwrap().wait().unwrap();
        assert!(status.success(), "{status}");
    }

    #[cfg(windows)]
    #[test]
    fn powershell_command_keeps_the_session_open_and_enables_profiles() {
        let command = terminal("pwsh.exe", "gpu-2");
        let args = command.get_args().collect::<Vec<_>>();
        assert_eq!(args[..2], ["-NoExit", "-Command"]);
        assert!(args[2].to_str().unwrap().contains("ssh.exe"));
    }

    #[test]
    fn ssh_actions_keep_the_original_alias_as_one_argument() {
        let alias = "-o 'x';$(echo test)&%PATH%\"";
        #[cfg(target_os = "macos")]
        let command = terminal(&clipboard(alias).unwrap());
        assert_eq!(clipboard("gpu-2").unwrap(), "ssh gpu-2");
        assert!(clipboard("gpu\nother").is_err());
        #[cfg(all(unix, not(target_os = "macos")))]
        let command = terminal(alias);
        #[cfg(unix)]
        let args = command.get_args().collect::<Vec<_>>();
        #[cfg(all(unix, not(target_os = "macos")))]
        assert!(args.ends_with(&[std::ffi::OsStr::new("--"), std::ffi::OsStr::new(alias)]));
        #[cfg(unix)]
        assert_eq!(
            shlex::split(&clipboard(alias).unwrap()).unwrap(),
            ["ssh", "--", alias]
        );
        #[cfg(target_os = "macos")]
        assert_eq!(
            args.last().unwrap().to_str().unwrap(),
            clipboard(alias).unwrap()
        );
        #[cfg(windows)]
        {
            let command = terminal("pwsh.exe", alias);
            assert!(
                command
                    .get_envs()
                    .any(|(key, value)| key == "FLEETOP_SSH_ARGS"
                        && value.unwrap() == r#"-- "-o 'x';$(echo test)&%PATH%\"""#)
            );
            let line = clipboard("a\\\"b\\").unwrap();
            let units = line
                .split_once("[char[]](")
                .unwrap()
                .1
                .split(')')
                .next()
                .unwrap();
            let args: Vec<u16> = units.split(',').map(|u| u.parse().unwrap()).collect();
            assert_eq!(String::from_utf16(&args).unwrap(), r#"-- "a\\\"b\\""#);
            assert!(!clipboard(alias).unwrap().contains("$(echo test)"));
        }
    }
}
