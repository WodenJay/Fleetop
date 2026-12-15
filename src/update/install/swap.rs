use std::{
    io,
    path::{Path, PathBuf},
};

// Keep a complete application at the install path throughout the swap.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn exchange(target: &Path, next: &Path) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let target = CString::new(target.as_os_str().as_bytes())?;
    let next = CString::new(next.as_os_str().as_bytes())?;
    // SAFETY: both NUL-terminated paths live across the syscall.
    #[cfg(target_os = "linux")]
    let result = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            target.as_ptr(),
            libc::AT_FDCWD,
            next.as_ptr(),
            libc::RENAME_EXCHANGE,
        )
    };
    #[cfg(target_os = "macos")]
    let result = unsafe { libc::renamex_np(target.as_ptr(), next.as_ptr(), libc::RENAME_SWAP) };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(windows)]
fn replace_file(target: &Path, next: &Path, backup: &Path) -> io::Result<()> {
    use std::{os::windows::ffi::OsStrExt, ptr};
    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain([0]).collect()
    }
    // SAFETY: the three UTF-16 buffers are NUL-terminated and live for the call.
    let result = unsafe {
        windows_sys::Win32::Storage::FileSystem::ReplaceFileW(
            wide(target).as_ptr(),
            wide(next).as_ptr(),
            wide(backup).as_ptr(),
            0,
            ptr::null(),
            ptr::null(),
        )
    };
    if result == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(super) fn install(target: &Path, next: &Path) -> io::Result<PathBuf> {
    #[cfg(windows)]
    {
        let backup = next.with_file_name("previous.exe");
        replace_file(target, next, &backup)?;
        Ok(backup)
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        exchange(target, next)?;
        Ok(next.to_owned())
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    Err(io::ErrorKind::Unsupported.into())
}

pub(super) fn restore(target: &Path, backup: &Path) -> io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    return exchange(target, backup);
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    std::fs::rename(backup, target)
}
