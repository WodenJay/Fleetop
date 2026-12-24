use super::Status;
use std::{env, fs, io, path::PathBuf};

fn path() -> io::Result<PathBuf> {
    dirs::config_dir()
        .map(|dir| dir.join("autostart/fleetop.desktop"))
        .ok_or_else(|| io::Error::other("No settings directory"))
}

fn entry(exe: &str) -> String {
    // Exec quoting is parsed after desktop-file string escapes.
    let exe = exe
        .replace('%', "%%")
        .replace('\\', r"\\\\")
        .replace('"', r#"\\""#)
        .replace('$', r"\\$")
        .replace('`', r"\\`");
    format!("[Desktop Entry]\nType=Application\nName=Fleetop\nExec=\"{exe}\" --autostart\n")
}

fn status(file: &str) -> Status {
    let mut status = Status::Off;
    for line in file.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match (key.trim(), value.trim()) {
            ("Hidden", "true") | ("X-GNOME-Autostart-enabled", "false") => return Status::Blocked,
            ("Exec", cmd) if cmd.ends_with(" --autostart") => status = Status::On,
            _ => {}
        }
    }
    status
}

pub(super) fn read() -> io::Result<Status> {
    Ok(status(&fs::read_to_string(path()?)?))
}

pub(super) fn set(on: bool) -> io::Result<()> {
    let path = path()?;
    if !on {
        return fs::remove_file(path);
    }
    let mut exe = env::current_exe()?;
    // An AppImage mounts its executable under a temporary path.
    if let Some(dir) = env::var_os("APPDIR")
        && exe.starts_with(dir)
    {
        exe = fs::canonicalize(
            env::var_os("APPIMAGE").ok_or_else(|| io::Error::other("Missing AppImage path"))?,
        )?;
    }
    let exe = exe
        .to_str()
        .filter(|s| !s.contains(['\n', '\r']))
        .ok_or(io::ErrorKind::InvalidInput)?;
    super::install(&path, &entry(exe))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_entry_keeps_the_executable_one_literal_argument() {
        let file = entry(r#"/home/a b/$user/100% "test"/fleetop"#);
        assert!(file.contains(r#"Exec="/home/a b/\\$user/100%% \\"test\\"/fleetop" --autostart"#));
        assert_eq!(status(&file), Status::On);
        assert_eq!(status(&(file.clone() + "Hidden=true\n")), Status::Blocked);
        assert_eq!(
            status(&(file + "X-GNOME-Autostart-enabled=false\n")),
            Status::Blocked
        );
    }
}
