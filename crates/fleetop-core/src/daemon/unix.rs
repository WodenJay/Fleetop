use std::{
    fs::{self, File},
    io,
    os::unix::{
        fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt, symlink},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
};

pub(super) type Stream = UnixStream;
pub(super) struct Endpoint(PathBuf);
pub(super) struct Listener(UnixListener);
pub(super) struct Owner {
    path: PathBuf,
    _lock: File,
}

impl Drop for Owner {
    fn drop(&mut self) {
        // Unlink before releasing the lock, never after a successor can bind.
        let _ = fs::remove_file(&self.path);
    }
}

pub(super) fn endpoint(home: Option<&Path>) -> io::Result<Endpoint> {
    // SAFETY: geteuid takes no arguments and has no preconditions.
    let uid = unsafe { libc::geteuid() };
    let (dir, name) = if let Some(home) = home {
        let meta = home.symlink_metadata()?;
        if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o022 != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        (home.canonicalize()?.join(".ipc"), "s")
    } else {
        // One machine-local name across login sessions and different TMPDIRs.
        (PathBuf::from(format!("/tmp/fleetop-{uid}")), "daemon.sock")
    };
    if let Err(e) = fs::DirBuilder::new().mode(0o700).create(&dir)
        && e.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(e);
    }
    let meta = dir.symlink_metadata()?;
    if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(Endpoint(dir.join(name)))
}

impl Endpoint {
    fn with_socket<T>(&self, op: impl FnOnce(&Path) -> io::Result<T>) -> io::Result<T> {
        // macOS sun_path has 104 bytes including the terminating NUL.
        if self.0.as_os_str().len() < 104 {
            return op(&self.0);
        }
        let alias = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in("/tmp")?;
        let link = alias.path().join("d");
        symlink(self.0.parent().unwrap(), &link)?;
        op(&link.join(self.0.file_name().unwrap()))
    }

    fn socket_exists(&self) -> io::Result<bool> {
        match self.0.symlink_metadata() {
            Ok(meta) if meta.file_type().is_socket() => Ok(true),
            Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    pub fn connect(&self) -> io::Result<Option<Stream>> {
        if !self.socket_exists()? {
            return Ok(None);
        }
        match self.with_socket(|path| Stream::connect(path)) {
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

    pub fn listen(self) -> io::Result<(Listener, Owner)> {
        let lock = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .custom_flags(libc::O_NOFOLLOW)
            .open(self.0.with_extension("lock"))?;
        lock.try_lock()?;
        // Only the lock holder can replace a socket left over from a crash.
        if self.socket_exists()? {
            fs::remove_file(&self.0)?;
        }
        let listener = self.with_socket(|path| UnixListener::bind(path))?;
        Ok((
            Listener(listener),
            Owner {
                path: self.0,
                _lock: lock,
            },
        ))
    }
}

impl Listener {
    pub fn accept(&mut self) -> io::Result<Stream> {
        self.0.accept().map(|(s, _)| s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn isolated_restart_reclaims_only_the_stale_socket() {
        let root = crate::support::Home::new();
        let home = root.path().join("x".repeat(110));
        fs::DirBuilder::new().mode(0o700).create(&home).unwrap();
        let local = || endpoint(Some(&home)).unwrap();
        let path = local().0;
        assert!(path.starts_with(home.canonicalize().unwrap()));
        drop(
            local()
                .with_socket(|path| UnixListener::bind(path))
                .unwrap(),
        );
        // A concurrent fork can retain the listener until its child execs.
        let deadline = Instant::now() + Duration::from_secs(2);
        while local().connect().unwrap().is_some() {
            assert!(Instant::now() < deadline, "socket still live");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(path.exists());
        let (listener, owner) = local().listen().unwrap();
        assert!(matches!(local().listen(), Err(e) if e.kind() == io::ErrorKind::WouldBlock));
        assert!(local().connect().unwrap().is_some());
        drop(owner);
        assert!(!path.exists());
        // A concurrent fork can also retain the lock descriptor until exec.
        let deadline = Instant::now() + Duration::from_secs(2);
        let (_replacement, _owner) = loop {
            match local().listen() {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                result => break result.unwrap(),
            }
        };
        drop(listener);
        assert!(local().connect().unwrap().is_some());
    }

    #[test]
    fn isolated_endpoint_rejects_redirects_and_preserves_unrelated_files() {
        let root = crate::support::Home::new();
        let home = root.path().join("home");
        fs::DirBuilder::new().mode(0o700).create(&home).unwrap();
        let ipc = home.join(".ipc");
        symlink(root.path(), &ipc).unwrap();
        assert!(endpoint(Some(&home)).is_err());
        fs::remove_file(ipc).unwrap();
        let local = endpoint(Some(&home)).unwrap();
        let path = local.0.clone();
        fs::write(&path, "keep").unwrap();
        assert!(local.listen().is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "keep");
    }
}
