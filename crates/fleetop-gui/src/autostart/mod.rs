#[cfg_attr(windows, path = "windows.rs")]
#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(target_os = "macos", path = "macos.rs")]
mod platform;

use crate::settings::{CloseAction, Layout};
use std::io;

#[derive(Debug, PartialEq, Eq)]
enum Status {
    Off,
    On,
    Blocked,
}

fn status() -> io::Result<Status> {
    match platform::read() {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Status::Off),
        result => result,
    }
}

pub fn allows_autostart(layout: &Layout) -> bool {
    layout.close == CloseAction::Hide
}

/// The OS owns the preference except while Quit suspends it.
pub fn preference(layout: &Layout) -> bool {
    match layout.close {
        CloseAction::Quit => layout.paused_autostart,
        CloseAction::Hide => matches!(status(), Ok(Status::On)),
    }
}

pub fn change_close(layout: &mut Layout, close: CloseAction) {
    if layout.close == close {
        return;
    }
    let current = status();
    match close {
        CloseAction::Quit => {
            layout.paused_autostart = matches!(current, Ok(Status::On));
            if matches!(current, Ok(Status::On | Status::Blocked)) {
                apply(false);
            }
        }
        CloseAction::Hide => {
            if layout.paused_autostart && matches!(current, Ok(Status::Off)) {
                apply(true);
            }
            layout.paused_autostart = false;
        }
    }
    layout.close = close;
}

pub fn apply(on: bool) {
    if let Err(err) = platform::set(on) {
        eprintln!("Cannot change automatic startup: {err}");
    }
}

#[cfg(unix)]
fn install(path: &std::path::Path, contents: &str) -> io::Result<()> {
    use std::io::Write;
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(contents.as_bytes())?;
    file.persist(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quit_remembers_a_paused_start_across_launches() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layout.json");
        let mut layout = Layout::open(Some(path.clone()));
        assert!(!layout.paused_autostart);
        layout.close = CloseAction::Quit;
        layout.paused_autostart = true;
        layout.save();
        let loaded = Layout::open(Some(path));
        assert!(preference(&loaded));
        assert!(!allows_autostart(&loaded));
    }
}
