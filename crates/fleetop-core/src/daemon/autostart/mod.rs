#[cfg_attr(windows, path = "windows.rs")]
#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(target_os = "macos", path = "macos.rs")]
mod platform;

use std::io;

#[derive(Debug, PartialEq, Eq)]
enum Status {
    Off,
    On,
    Blocked,
}

pub(super) fn preference(change: Option<bool>) -> io::Result<bool> {
    if let Some(home) = super::home() {
        let path = home.join("login");
        match change {
            Some(true) => {
                #[cfg(windows)]
                let command = platform::command()?.to_string_lossy();
                #[cfg(unix)]
                let command = "--autostart";
                std::fs::write(&path, command)?;
            }
            Some(false) if path.try_exists()? => std::fs::remove_file(&path)?,
            _ => {}
        }
        return path.try_exists();
    }
    if let Some(on) = change {
        platform::set(on)?;
    }
    match platform::read() {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        result => result.map(|status| status == Status::On),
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
