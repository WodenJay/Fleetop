use std::{ffi::CString, io, os::unix::ffi::OsStrExt, path::Path};

// Keep a complete application at the install path throughout the swap.
pub(super) fn exchange(target: &Path, next: &Path) -> io::Result<()> {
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
