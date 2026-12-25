//! Give each long-lived monitor its own small hidden console. Sharing one
//! would also share input, code pages and broadcasts from proxy commands.
//! `CommandExt` cannot request STARTF_USECOUNTCHARS.
use crate::process::quote_arg;
use async_process::{Child, Command};
use std::{
    env,
    ffi::{OsStr, OsString},
    io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation},
    System::Threading::*,
};

// Use the executable that std actually found for `ssh -G`. Never let
// CreateProcess search the current directory for an unqualified program.
pub(super) fn executable_path(child: &Child) -> Option<OsString> {
    let mut path = vec![0; 32768];
    let mut len = path.len() as u32;
    // SAFETY: child owns the process handle and len is the buffer size in WCHARs.
    unsafe {
        QueryFullProcessImageNameW(child.as_raw_handle(), 0, path.as_mut_ptr(), &mut len) != 0
    }
    .then(|| OsString::from_wide(&path[..len as usize]))
}

pub(in crate::transport) struct Process(pub(super) OwnedHandle);

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: the owned process handle cannot be reused before it is closed.
        // Like kill_on_drop, cancellation need not wait for the process to exit.
        unsafe { TerminateProcess(self.0.as_raw_handle(), 1) };
    }
}

fn command_line(cmd: &Command) -> io::Result<Vec<u16>> {
    let mut line = String::new();
    for arg in std::iter::once(cmd.get_program()).chain(cmd.get_args()) {
        let arg = arg
            .to_str()
            .filter(|s| !s.contains('\0'))
            .ok_or(io::ErrorKind::InvalidInput)?;
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(&quote_arg(arg));
    }
    Ok(line.encode_utf16().chain([0]).collect())
}

fn environment(cmd: &Command) -> Vec<u16> {
    let mut vars: Vec<_> = env::vars_os().collect();
    for (key, value) in cmd.get_envs() {
        vars.retain(|(k, _)| !k.eq_ignore_ascii_case(key));
        if let Some(value) = value {
            vars.push((key.to_owned(), value.to_owned()));
        }
    }
    vars.sort_by_cached_key(|(key, _)| key.to_string_lossy().to_uppercase());
    let mut block = Vec::new();
    for (key, value) in vars {
        block.extend(key.encode_wide());
        block.push(b'=' as u16);
        block.extend(value.encode_wide());
        block.push(0);
    }
    block.push(0);
    block
}

pub(super) fn launch(
    cmd: &Command,
    executable: &OsStr,
    stdin: io::PipeReader,
    stdout: io::PipeWriter,
    stderr: io::PipeWriter,
) -> io::Result<Process> {
    let program: Vec<_> = executable.encode_wide().chain([0]).collect();
    let mut line = command_line(cmd)?;
    let env = environment(cmd);
    let handles = [
        stdin.as_raw_handle(),
        stdout.as_raw_handle(),
        stderr.as_raw_handle(),
    ];
    let mut info = STARTUPINFOEXW {
        StartupInfo: STARTUPINFOW {
            cb: size_of::<STARTUPINFOEXW>() as u32,
            dwFlags: STARTF_USECOUNTCHARS | STARTF_USESTDHANDLES,
            dwXCountChars: 80,
            dwYCountChars: 25,
            hStdInput: handles[0],
            hStdOutput: handles[1],
            hStdError: handles[2],
            ..Default::default()
        },
        ..Default::default()
    };
    let mut process = PROCESS_INFORMATION::default();
    let mut bytes = 0;
    // SAFETY: size probe with no output buffer, then pointer-aligned storage
    // kept alive until the attribute list is deleted. Only pass the three pipes.
    unsafe {
        InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut bytes);
        let mut storage = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        info.lpAttributeList = storage.as_mut_ptr().cast();
        if bytes == 0
            || InitializeProcThreadAttributeList(info.lpAttributeList, 1, 0, &mut bytes) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let result = (|| {
            let _lock = crate::process::spawn_lock();
            // Close every inheritable end before releasing the lock, including on failure.
            let _ends = (stdin, stdout, stderr);
            for handle in handles {
                if SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) == 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            if UpdateProcThreadAttribute(
                info.lpAttributeList,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                handles.as_ptr().cast(),
                size_of_val(&handles),
                null_mut(),
                null(),
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            // All strings are terminated, the command line is writable and the
            // attribute list, handles and environment live through CreateProcessW.
            if CreateProcessW(
                program.as_ptr(),
                line.as_mut_ptr(),
                null(),
                null(),
                1,
                CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT,
                env.as_ptr().cast(),
                null(),
                (&raw const info).cast(),
                &mut process,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            drop(OwnedHandle::from_raw_handle(process.hThread));
            Ok(Process(OwnedHandle::from_raw_handle(process.hProcess)))
        })();
        DeleteProcThreadAttributeList(info.lpAttributeList);
        result
    }
}
