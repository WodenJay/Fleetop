#[path = "../support/child.rs"]
mod child;
#[allow(
    dead_code,
    reason = "Each integration test binary uses a subset of the shared fixtures"
)]
#[path = "../support/mod.rs"]
mod support;

mod inventory;
mod recovery;
mod retarget;
mod stream;

use child::SpawnGuarded;
use std::io::{BufRead, BufReader};
use std::process::Stdio;
#[cfg(windows)]
use std::time::{Duration, Instant};
use support::Fleet;

fn frames(watch: &mut std::process::Child) -> impl Iterator<Item = serde_json::Value> + use<> {
    BufReader::new(watch.stdout.take().unwrap())
        .lines()
        .map(|line| serde_json::from_str(&line.unwrap()).unwrap())
}

#[cfg(windows)]
fn interrupt(pid: u32) {
    use std::{os::windows::process::CommandExt, process::Command};
    // Only the helper attaches to the watch's private, windowless console.
    use std::io::Write;
    let mut helper = Command::new(std::env::current_exe().unwrap())
        .creation_flags(0x08000000)
        .args(["--exact", "send_interrupt", "--ignored"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn_guarded();
    writeln!(helper.stdin.take().unwrap(), "{pid}").unwrap();
    assert!(helper.wait().unwrap().success());
}

#[cfg(windows)]
#[ignore = "helper process for interrupting one private console"]
#[test]
fn send_interrupt() {
    use windows_sys::Win32::System::Console::*;
    if !std::env::args()
        .skip(1)
        .eq(["--exact", "send_interrupt", "--ignored"])
    {
        return;
    }
    let mut request = String::new();
    std::io::stdin().read_line(&mut request).unwrap();
    let pid = request.trim().parse().unwrap();
    // SAFETY: this process has no shared console. Ignore its own broadcast.
    unsafe {
        FreeConsole();
        assert_ne!(AttachConsole(pid), 0);
        assert_ne!(SetConsoleCtrlHandler(None, 1), 0);
        let mut clients = [0; 4];
        assert_eq!(GetConsoleProcessList(clients.as_mut_ptr(), 4), 2);
        assert!(clients[..2].contains(&pid) && clients[..2].contains(&std::process::id()));
        assert_ne!(GenerateConsoleCtrlEvent(CTRL_C_EVENT, 0), 0);
        let start = Instant::now();
        while GetConsoleProcessList(clients.as_mut_ptr(), 4) > 1
            && start.elapsed() < Duration::from_secs(2)
        {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[cfg(unix)]
fn interrupt(pid: u32) {
    // SAFETY: pid belongs to the child we have not yet reaped.
    assert_eq!(unsafe { libc::kill(pid as _, libc::SIGINT) }, 0);
}

#[test]
fn interrupt_only_ends_the_selected_watch() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.sample("train", 1024);
    let mut watch = fleet
        .cli(&["status", "--watch", "--json", "--count", "5"])
        .stdout(Stdio::piped())
        .spawn_guarded();
    let mut first = String::new();
    BufReader::new(watch.stdout.as_mut().unwrap())
        .read_line(&mut first)
        .unwrap();
    assert!(first.contains("train"));
    let mut other = fleet.client();
    let mut stream = other.subscribe(vec![]);
    assert_eq!(
        stream.next_status().unwrap().servers[0].memory.total_mib,
        Some(1024)
    );
    interrupt(watch.id());
    assert_eq!(watch.wait().unwrap().code(), Some(130));
    fleet.sample("train", 4096);
    assert_eq!(
        stream.next_status().unwrap().servers[0].memory.total_mib,
        Some(4096)
    );
    assert_eq!(fleet.sessions("train"), 1);
}
