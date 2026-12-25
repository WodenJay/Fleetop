use std::{
    fs::File,
    io,
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Authorization::*, *},
    Storage::FileSystem::*,
    System::{Pipes::*, Threading::*},
};

pub(super) type Stream = File;

pub(super) fn launch(generation: u128) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let exe: Vec<_> = super::installation::Installed::resident_executable()?
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect();
    let mut args: Vec<_> = format!("fleetop {} {generation}", super::ENTRY)
        .encode_utf16()
        .chain([0])
        .collect();
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut process = PROCESS_INFORMATION::default();
    // No inherited handles: even unused copies of the invoking terminal's
    // redirected pipes would keep a caller waiting for EOF indefinitely.
    // SAFETY: both strings are terminated, the command line is writable and
    // the two returned handles are closed exactly once on success.
    unsafe {
        if CreateProcessW(
            exe.as_ptr(),
            args.as_mut_ptr(),
            null_mut(),
            null_mut(),
            0,
            CREATE_NO_WINDOW,
            null_mut(),
            null_mut(),
            &startup,
            &mut process,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        CloseHandle(process.hThread);
        CloseHandle(process.hProcess);
    }
    Ok(())
}

fn sid_string(sid: PSID) -> io::Result<String> {
    let mut text = null_mut();
    // SAFETY: callers keep the token buffer or security descriptor alive. The
    // converted SID is a NUL-terminated ASCII allocation owned by LocalFree.
    unsafe {
        if ConvertSidToStringSidA(sid, &mut text) == 0 {
            return Err(io::Error::last_os_error());
        }
        let sid = std::ffi::CStr::from_ptr(text.cast())
            .to_string_lossy()
            .into_owned();
        LocalFree(text.cast());
        Ok(sid)
    }
}

pub(super) struct Endpoint {
    sid: String,
    name: String,
}

impl Endpoint {
    pub fn new(suffix: &str) -> io::Result<Self> {
        let mut token = null_mut();
        // SAFETY: use the process token (not an environment-supplied username).
        // The aligned buffer holds TOKEN_USER and its variable-length SID.
        let sid = unsafe {
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(io::Error::last_os_error());
            }
            let token = OwnedHandle::from_raw_handle(token);
            let mut len = 0;
            GetTokenInformation(token.as_raw_handle(), TokenUser, null_mut(), 0, &mut len);
            let mut data = vec![0usize; (len as usize).div_ceil(size_of::<usize>())];
            if GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                data.as_mut_ptr().cast(),
                len,
                &mut len,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            sid_string((*data.as_ptr().cast::<TOKEN_USER>()).User.Sid)?
        };
        let name = format!(r"\\.\pipe\Fleetop-{sid}{suffix}");
        Ok(Self { sid, name })
    }

    pub fn connect(&self) -> io::Result<Option<Stream>> {
        // Never lend an impersonation token to a squatter at the public name.
        let pipe = loop {
            match File::options()
                .read(true)
                .write(true)
                .security_qos_flags(SECURITY_IDENTIFICATION)
                .open(&self.name)
            {
                Ok(file) => break file,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                    if !self.wait_for_pipe()? {
                        return Ok(None);
                    }
                }
                Err(e) => return Err(e),
            }
        };
        let mut owner = null_mut();
        let mut descriptor = null_mut();
        // SAFETY: the pipe remains open and owner points into descriptor until LocalFree.
        unsafe {
            let code = GetSecurityInfo(
                pipe.as_raw_handle(),
                SE_KERNEL_OBJECT,
                OWNER_SECURITY_INFORMATION,
                &mut owner,
                null_mut(),
                null_mut(),
                null_mut(),
                &mut descriptor,
            );
            if code != ERROR_SUCCESS {
                return Err(io::Error::from_raw_os_error(code as i32));
            }
            let sid = sid_string(owner);
            LocalFree(descriptor);
            if sid? != self.sid {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
        }
        Ok(Some(pipe))
    }

    fn wait_for_pipe(&self) -> io::Result<bool> {
        let name: Vec<_> = self.name.encode_utf16().chain([0]).collect();
        // SAFETY: name is terminated and lives until the call returns.
        if unsafe { WaitNamedPipeW(name.as_ptr(), 2000) } != 0 {
            return Ok(true);
        }
        // Restart can remove the last busy instance between open and wait.
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::NotFound {
            return Ok(false);
        }
        Err(error)
    }

    fn pipe(&self, first: bool) -> io::Result<File> {
        let name: Vec<_> = self.name.encode_utf16().chain([0]).collect();
        let acl: Vec<_> = format!("O:{0}D:P(A;;GA;;;{0})", self.sid)
            .encode_utf16()
            .chain([0])
            .collect();
        let mut security = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            ..Default::default()
        };
        let flags = PIPE_ACCESS_DUPLEX
            | if first {
                FILE_FLAG_FIRST_PIPE_INSTANCE
            } else {
                0
            };
        // SAFETY: both strings are terminated; CreateNamedPipe copies the ACL.
        unsafe {
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                acl.as_ptr(),
                SDDL_REVISION_1,
                &mut security.lpSecurityDescriptor,
                null_mut(),
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            let handle = CreateNamedPipeW(
                name.as_ptr(),
                flags,
                PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                16384,
                16384,
                0,
                &security,
            );
            let result = if handle == INVALID_HANDLE_VALUE {
                Err(io::Error::last_os_error())
            } else {
                Ok(File::from_raw_handle(handle))
            };
            LocalFree(security.lpSecurityDescriptor);
            result
        }
    }

    pub fn listen(self) -> io::Result<Listener> {
        let next = self.pipe(true)?;
        Ok(Listener {
            endpoint: self,
            next,
        })
    }
}

#[test]
fn restart_can_remove_a_busy_pipe_before_the_wait() {
    let endpoint = Endpoint::new(&format!("-restart-test-{}", std::process::id())).unwrap();
    let listener = endpoint.pipe(true).unwrap();
    let client = endpoint.connect().unwrap().unwrap();
    assert_eq!(
        File::open(&endpoint.name).unwrap_err().raw_os_error(),
        Some(ERROR_PIPE_BUSY as i32)
    );
    drop(client);
    drop(listener);
    assert!(!endpoint.wait_for_pipe().unwrap());
}

pub(super) struct Listener {
    endpoint: Endpoint,
    next: File,
}

impl Listener {
    pub fn accept(&mut self) -> io::Result<Stream> {
        // SAFETY: synchronous pipe; clients may connect before this call.
        if unsafe { ConnectNamedPipe(self.next.as_raw_handle(), null_mut()) } == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_PIPE_CONNECTED as i32)
                && error.raw_os_error() != Some(ERROR_NO_DATA as i32)
            {
                return Err(error);
            }
        }
        // Keep the name continuously claimed, even while no clients are attached.
        Ok(std::mem::replace(
            &mut self.next,
            self.endpoint.pipe(false)?,
        ))
    }
}
