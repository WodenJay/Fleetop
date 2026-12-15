use std::{
    fs::{self, File},
    io,
    path::Path,
};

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
    gate.lock()?;
    let active = open("instance.lock")?;
    if !restarting {
        match active.try_lock() {
            Ok(()) => active.unlock()?,
            Err(fs::TryLockError::WouldBlock) => return Ok(None),
            Err(fs::TryLockError::Error(err)) => return Err(err),
        }
    }
    // The updater waits for the replacement window before the old process quits.
    active.lock_shared()?;
    Ok(Some(active))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_instance_even_during_update_handoff() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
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
