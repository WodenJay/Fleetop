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
        let units = args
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
fn terminal(alias: &str) -> Command {
    use std::os::windows::process::CommandExt;
    // CREATE_NEW_CONSOLE uses the user's default console host, without cmd or wt parsing.
    let mut command = Command::new("ssh.exe");
    command.creation_flags(0x10).args(["--", alias]);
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

    #[test]
    fn ssh_actions_keep_the_original_alias_as_one_argument() {
        let alias = "-o 'x';$(echo test)&%PATH%\"";
        #[cfg(target_os = "macos")]
        let command = terminal(&clipboard(alias).unwrap());
        assert_eq!(clipboard("gpu-2").unwrap(), "ssh gpu-2");
        assert!(clipboard("gpu\nother").is_err());
        #[cfg(not(target_os = "macos"))]
        let command = terminal(alias);
        let args = command.get_args().collect::<Vec<_>>();
        #[cfg(not(target_os = "macos"))]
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
