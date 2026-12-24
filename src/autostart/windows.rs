use super::Status;
use std::{ffi::OsString, io};
use windows_registry::{CURRENT_USER, HSTRING};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const NAME: &str = "Fleetop";

fn path(key: &str) -> String {
    if crate::UI_SMOKE.get().is_some() {
        return format!(r"Software\Fleetop-Smoke-{}\{key}", std::process::id());
    }
    key.into()
}

fn command() -> io::Result<HSTRING> {
    let mut line = OsString::from("\"");
    line.push(std::env::current_exe()?);
    line.push("\" --autostart");
    Ok(line.into())
}

fn optional<T>(result: windows_registry::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        // HRESULT_FROM_WIN32(ERROR_FILE_NOT_FOUND) covers missing keys and values.
        Err(err) if err.code().0 as u32 == 0x80070002 => Ok(None),
        Err(err) => Err(err.into()),
    }
}

fn blocked() -> io::Result<bool> {
    let approval = optional(
        CURRENT_USER
            .open(path(APPROVED))
            .and_then(|key| key.get_value(NAME)),
    )?;
    Ok(approval.is_some_and(|value| !matches!(value.first(), Some(0 | 2 | 6))))
}

fn registered() -> io::Result<bool> {
    let entry = optional(
        CURRENT_USER
            .open(path(RUN))
            .and_then(|key| key.get_hstring(NAME)),
    )?;
    Ok(entry == Some(command()?))
}

pub(super) fn read() -> io::Result<Status> {
    if blocked()? {
        Ok(Status::Blocked)
    } else if registered()? {
        Ok(Status::On)
    } else {
        Ok(Status::Off)
    }
}

pub(super) fn set(on: bool) -> io::Result<()> {
    if on {
        CURRENT_USER
            .create(path(RUN))?
            .set_hstring(NAME, &command()?)?;
        if blocked()? {
            CURRENT_USER
                .options()
                .write()
                .open(path(APPROVED))?
                .remove_value(NAME)?;
        }
    } else if registered()? {
        CURRENT_USER
            .options()
            .write()
            .open(path(RUN))?
            .remove_value(NAME)?;
    }
    Ok(())
}
