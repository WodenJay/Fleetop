//! Use these wrappers for Windows child processes. std::process inherits all
//! inheritable handles, including temporary pipes from a concurrent native
//! SSH launch. Never hold the lock while waiting for a child or reading output.
use std::{io, process, sync::Mutex};

pub fn spawn_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn spawn(cmd: &mut process::Command) -> io::Result<process::Child> {
    let _lock = spawn_lock();
    cmd.spawn()
}

pub fn spawn_async(cmd: &mut async_process::Command) -> io::Result<async_process::Child> {
    let _lock = spawn_lock();
    cmd.spawn()
}
