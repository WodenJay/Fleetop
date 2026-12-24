use super::Status;
use std::{env, fs, io, path::PathBuf};

fn path() -> io::Result<PathBuf> {
    dirs::config_dir()
        .map(|dir| dir.join("autostart/fleetop.desktop"))
        .ok_or_else(|| io::Error::other("No settings directory"))
}

fn entry(exe: &str, appimage: bool) -> String {
    // Exec quoting is parsed after desktop-file string escapes.
    let exe = exe
        .replace('%', "%%")
        .replace('\\', r"\\\\")
        .replace('"', r#"\\""#)
        .replace('$', r"\\$")
        .replace('`', r"\\`");
    let runtime = if appimage {
        " --appimage-extract-and-run"
    } else {
        ""
    };
    format!(
        "[Desktop Entry]\nType=Application\nName=Fleetop\nExec=\"{exe}\"{runtime} --autostart\n"
    )
}

fn status(file: &str, desktops: &str) -> Status {
    let matches_desktop = |list: &str| {
        desktops
            .split(':')
            .any(|name| !name.is_empty() && list.split(';').any(|d| d == name))
    };
    let mut status = Status::Off;
    for line in file.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match (key.trim(), value.trim()) {
            ("Hidden", "true") | ("X-GNOME-Autostart-enabled", "false") => return Status::Blocked,
            ("OnlyShowIn", list) if !matches_desktop(list) => return Status::Blocked,
            ("NotShowIn", list) if matches_desktop(list) => return Status::Blocked,
            ("Exec", cmd) if cmd.ends_with(" --autostart") => status = Status::On,
            _ => {}
        }
    }
    status
}

pub(super) fn read() -> io::Result<Status> {
    let desktops = env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    Ok(status(&fs::read_to_string(path()?)?, &desktops))
}

pub(super) fn set(on: bool) -> io::Result<()> {
    let path = path()?;
    if !on {
        return fs::remove_file(path);
    }
    let exe = env::current_exe()?;
    let image = super::super::appimage(&exe)?;
    let exe = image
        .as_ref()
        .unwrap_or(&exe)
        .to_str()
        .filter(|s| !s.contains(['\n', '\r']))
        .ok_or(io::ErrorKind::InvalidInput)?;
    super::install(&path, &entry(exe, image.is_some()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appimage_works_without_fuse_and_respects_desktop_exclusions() {
        let file = entry("/home/a/Fleetop.AppImage", true);
        assert!(file.contains("--appimage-extract-and-run --autostart"));
        let excluded = file.clone() + "NotShowIn=KDE;GNOME;\n";
        assert_eq!(status(&excluded, "ubuntu:GNOME"), Status::Blocked);
        assert_eq!(status(&excluded, "XFCE"), Status::On);
        assert_eq!(
            status(&(file + "OnlyShowIn=KDE;\n"), "GNOME"),
            Status::Blocked
        );
    }

    #[test]
    fn desktop_entry_keeps_the_executable_one_literal_argument() {
        let file = entry(r#"/home/a b/$user/100% "test"/fleetop"#, false);
        assert!(file.contains(r#"Exec="/home/a b/\\$user/100%% \\"test\\"/fleetop" --autostart"#));
        assert_eq!(status(&file, "GNOME"), Status::On);
        assert_eq!(
            status(&(file.clone() + "Hidden=true\n"), "GNOME"),
            Status::Blocked
        );
        assert_eq!(
            status(&(file + "X-GNOME-Autostart-enabled=false\n"), "GNOME"),
            Status::Blocked
        );
    }
}
