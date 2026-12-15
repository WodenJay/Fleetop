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
    // Start-Process takes a raw Windows command line. Double backslashes
    // preceding a quote, including the closing delimiter.
    let mut args = String::from("-- \"");
    let mut slashes = 0;
    for c in alias.chars() {
        if c == '"' {
            args.extend(std::iter::repeat_n('\\', slashes + 1));
        }
        args.push(c);
        slashes = if c == '\\' { slashes + 1 } else { 0 };
    }
    args.extend(std::iter::repeat_n('\\', slashes));
    args.push('"');
    args
}

#[cfg(windows)]
fn terminal(shell: impl AsRef<std::ffi::OsStr>, alias: &str) -> Command {
    let mut command = Command::new(shell);
    command
        .creation_flags(0x10) // CREATE_NEW_CONSOLE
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
fn pwsh_on_path() -> Option<PathBuf> {
    env::split_paths(&env::var_os("PATH")?)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("pwsh.exe"))
        .find(|exe| {
            // PowerShell 6 also uses pwsh.exe. Probe without opening a console.
            exe.symlink_metadata().is_ok()
                && Command::new(exe)
                    .creation_flags(0x08000000) // CREATE_NO_WINDOW
                    .arg("-Version")
                    .output()
                    .is_ok_and(|out| {
                        out.status.success() && out.stdout.starts_with(b"PowerShell 7.")
                    })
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

#[cfg(windows)]
pub fn open(alias: &str) -> io::Result<()> {
    open_with(alias, pwsh_on_path().as_deref(), |command| {
        async_process::Command::from(command).spawn().map(drop)
    })
}

#[cfg(unix)]
pub fn open(alias: &str) -> io::Result<()> {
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

#[cfg(test)]
mod tests {
    use super::*;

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
