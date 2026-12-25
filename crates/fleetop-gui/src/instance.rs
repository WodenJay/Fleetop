use std::{
    fs::{self, File},
    io,
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::Path,
    time::Duration,
};

pub fn directory() -> std::path::PathBuf {
    if let Some(dir) = crate::UI_SMOKE.get() {
        return dir.clone();
    }
    dirs::data_local_dir()
        .expect("locate local data directory")
        .join("Fleetop")
}

pub fn acquire(dir: &Path, restarting: bool) -> io::Result<Option<File>> {
    fs::create_dir_all(dir)?;
    let open = |name: &str| {
        File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join(name))
    };
    // Serialize the gap between checking for a running app and taking its shared lock.
    let gate = open("startup.lock")?;
    // On Windows the helper holds this gate until the replacement is ready.
    if !restarting {
        // Don't queue a launch of the trial binary across a rollback.
        match gate.try_lock() {
            Ok(()) => (),
            Err(fs::TryLockError::WouldBlock) => return Ok(None),
            Err(fs::TryLockError::Error(err)) => return Err(err),
        }
    }
    let active = open("instance.lock")?;
    if !restarting {
        match active.try_lock() {
            Ok(()) => active.unlock()?,
            Err(fs::TryLockError::WouldBlock) => return Ok(None),
            Err(fs::TryLockError::Error(err)) => return Err(err),
        }
    }
    // The helper and the replacement can overlap during handoff.
    active.lock_shared()?;
    Ok(Some(active))
}

/// Accepts show requests from later launches. Loopback only, so no firewall prompt.
pub fn listen(dir: &Path) -> io::Result<TcpListener> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    fs::write(
        dir.join("instance.port"),
        listener.local_addr()?.port().to_string(),
    )?;
    Ok(listener)
}

/// Asks the running instance to show its window; a connection is the whole request.
pub fn show(dir: &Path) -> io::Result<()> {
    let port = fs::read_to_string(dir.join("instance.port"))?
        .trim()
        .parse()
        .map_err(io::Error::other)?;
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    TcpStream::connect_timeout(&address, Duration::from_secs(1)).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn later_launch_reaches_the_listener() -> io::Result<()> {
        let dir = crate::support::Home::new();
        let listener = listen(dir.path())?;
        show(dir.path())?;
        listener.accept()?;
        Ok(())
    }

    #[test]
    fn only_replacement_can_start_while_helper_holds_gate() -> io::Result<()> {
        let dir = crate::support::Home::new();
        let gate = File::create(dir.path().join("startup.lock"))?;
        gate.lock()?;
        assert!(acquire(dir.path(), false)?.is_none());
        assert!(acquire(dir.path(), true)?.is_some());
        Ok(())
    }

    #[test]
    fn only_one_instance_even_during_update_handoff() -> io::Result<()> {
        let dir = crate::support::Home::new();
        let start = || acquire(dir.path(), false);
        let first = start()?.unwrap();
        assert!(start()?.is_none());
        let replacement = acquire(dir.path(), true)?.unwrap();
        assert!(start()?.is_none());
        drop(first);
        assert!(start()?.is_none());
        drop(replacement);
        assert!(start()?.is_some());
        Ok(())
    }
}
