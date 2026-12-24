use std::{
    fs::{self, File},
    io,
    os::unix::{
        fs::{DirBuilderExt, MetadataExt},
        net::{UnixListener, UnixStream},
    },
    path::PathBuf,
};

pub(super) type Stream = UnixStream;
pub(super) struct Endpoint(PathBuf);
pub(super) struct Listener {
    socket: UnixListener,
    _lock: File,
}

impl Endpoint {
    pub fn new(suffix: &str) -> io::Result<Self> {
        // SAFETY: geteuid takes no arguments and has no preconditions.
        let uid = unsafe { libc::geteuid() };
        // One machine-local name across login sessions and different TMPDIRs.
        let dir = PathBuf::from(format!("/tmp/fleetop-{uid}"));
        if let Err(e) = fs::DirBuilder::new().mode(0o700).create(&dir)
            && e.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(e);
        }
        let meta = dir.symlink_metadata()?;
        if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(Self(dir.join(format!("daemon{suffix}.sock"))))
    }

    pub fn connect(&self) -> io::Result<Option<Stream>> {
        match Stream::connect(&self.0) {
            Ok(socket) => Ok(Some(socket)),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) =>
            {
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    pub fn listen(self) -> io::Result<Listener> {
        let lock = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.0.with_extension("lock"))?;
        lock.try_lock()?;
        // Only the lock holder can replace a socket left over from a crash.
        if let Err(e) = fs::remove_file(&self.0)
            && e.kind() != io::ErrorKind::NotFound
        {
            return Err(e);
        }
        Ok(Listener {
            socket: UnixListener::bind(self.0)?,
            _lock: lock,
        })
    }
}

impl Listener {
    pub fn accept(&mut self) -> io::Result<Stream> {
        self.socket.accept().map(|(s, _)| s)
    }
}
