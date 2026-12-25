use crate::child;
use crate::child::SpawnGuarded;
use crate::support::Fleet;
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::process::Stdio;
use std::time::{Duration, Instant};

#[test]
fn intentional_shutdown_ends_existing_clients_without_relaunching() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.sample("train", 1024);
    for cli in [true, false] {
        let mut watches = ["0.2", "6"].map(|interval| {
            let mut watch = fleet
                .cli(&[
                    "status",
                    "--watch",
                    "--json",
                    "--interval",
                    interval,
                    "--count",
                    "15",
                ])
                .stdout(Stdio::piped())
                .spawn_guarded();
            let mut lines = BufReader::new(watch.stdout.take().unwrap()).lines();
            assert!(lines.next().unwrap().unwrap().contains("1024"));
            (watch, lines)
        });
        let connect = || {
            fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
                .unwrap()
                .unwrap()
        };
        let mut viewer = connect();
        let mut feed = viewer.dashboard();
        feed.next_frame().unwrap();
        if cli {
            assert_eq!(fleet.json(&["daemon", "stop"], 0)["data"]["running"], false);
        } else {
            connect().shutdown().unwrap();
        }
        let stopped = Instant::now();
        assert!(
            feed.next_frame()
                .err()
                .unwrap()
                .to_string()
                .contains("intentionally stopped")
        );
        for (watch, lines) in &mut watches {
            let last: Value = serde_json::from_str(&lines.last().unwrap().unwrap()).unwrap();
            assert!(
                last["errors"][0]["message"]
                    .as_str()
                    .unwrap()
                    .contains("intentionally stopped")
            );
            assert_eq!(watch.wait().unwrap().code(), Some(1));
        }
        assert!(stopped.elapsed() < Duration::from_secs(3));
        std::fs::File::options()
            .write(true)
            .open(fleet.0.path().join("train.active"))
            .unwrap()
            .try_lock()
            .unwrap();
        for args in [
            &["--help"][..],
            &["--version"],
            &["hosts"],
            &["daemon", "stop"],
        ] {
            assert!(fleet.cli(args).output().unwrap().status.success());
        }
        assert_eq!(
            fleet.json(&["daemon", "status"], 0)["data"]["running"],
            false
        );
        assert_eq!(fleet.sessions("train"), if cli { 1 } else { 2 });
    }
}

#[test]
fn recovery_spawned_before_stop_cannot_claim_the_vacant_endpoint() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.sample("train", 1024);
    fleet.json(&["status"], 0);
    fleet.json(&["daemon", "stop"], 0);
    // Model a recovery child scheduled only after the old owner has exited.
    let mut late = fleet.cli(&["--fleetop-resident", "0"]).spawn_guarded();
    let start = Instant::now();
    while late.try_wait().unwrap().is_none() {
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "stale recovery took ownership"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let delayed = fleet
        .cli(&["status"])
        .env("FLEETOP_LAUNCH_GENERATION", "0")
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&delayed.stderr).contains("intentionally stopped"));
    assert_eq!(fleet.sessions("train"), 1);
    assert_eq!(fleet.json(&["daemon", "start"], 0)["data"]["running"], true);
}

fn start_resident(fleet: &Fleet) -> (child::Guard, fleetop_core::daemon::Client) {
    let resident = fleet.cli(&["--fleetop-resident"]).spawn_guarded();
    let started = Instant::now();
    let viewer = loop {
        if let Some(client) =
            fleetop_core::daemon::Client::connect_isolated(fleet.0.path()).unwrap()
        {
            break client;
        }
        assert!(started.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(20));
    };
    (resident, viewer)
}

#[test]
fn crash_cleanup_removes_the_fixture_even_without_a_replacement() {
    let fleet = Fleet::new();
    let root = fleet.0.path().to_owned();
    fleet.configure("Host train", "{}");
    fleet.sample("train", 1024);
    let (mut resident, mut viewer) = start_resident(&fleet);
    viewer.dashboard().next_frame().unwrap();
    resident.kill().unwrap();
    resident.wait().unwrap();
    drop(viewer);
    // Windows can keep the image locked briefly after the parent exits.
    #[cfg(windows)]
    let releasing = {
        use std::os::windows::fs::OpenOptionsExt;
        let image = std::fs::File::options()
            .read(true)
            .share_mode(1)
            .open(root.join("ssh.exe"))
            .unwrap();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            drop(image);
        })
    };
    drop(fleet);
    #[cfg(windows)]
    releasing.join().unwrap();
    let leaked = root.exists();
    if leaked {
        std::fs::remove_dir_all(&root).unwrap();
    }
    assert!(!leaked, "fixture leaked: {root:?}");
}

#[test]
fn failed_recovery_explains_the_outage_without_another_collector() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.sample("train", 1024);
    let (mut resident, mut viewer) = start_resident(&fleet);
    let mut dashboard = viewer.dashboard();
    dashboard.next_frame().unwrap();
    let mut watch = fleet
        .cli(&[
            "status",
            "--watch",
            "--json",
            "--interval",
            "0.1",
            "--count",
            "10",
        ])
        .stdout(Stdio::piped())
        .spawn_guarded();
    let mut lines = BufReader::new(watch.stdout.take().unwrap()).lines();
    assert!(lines.next().unwrap().unwrap().contains("1024"));
    std::fs::write(fleet.0.path().join("Fleetop/layout.json"), "broken").unwrap();
    resident.kill().unwrap();
    resident.wait().unwrap();
    let error = dashboard.next_frame().err().unwrap();
    assert!(error.to_string().contains("Cannot reconnect"), "{error}");
    let last: Value = serde_json::from_str(&lines.last().unwrap().unwrap()).unwrap();
    let reason = last["errors"][0]["message"].as_str().unwrap();
    assert!(
        reason.contains("Cannot reconnect") && reason.contains("settings"),
        "{reason}"
    );
    assert_eq!(watch.wait().unwrap().code(), Some(1));
    assert_eq!(fleet.sessions("train"), 1);
}

#[test]
fn dashboard_and_watches_share_recovery_after_crash_and_restart() {
    let fleet = Fleet::new();
    fleet.configure("Host train eval private", r#"{"hidden":["private"]}"#);
    fleet.sample("train", 1024);
    fleet.sample("private", 1024);
    fleet.sample("eval", 256);
    let (mut resident, mut viewer) = start_resident(&fleet);
    let mut dashboard = viewer.dashboard();
    let mut watches = ["private", ""].map(|alias| {
        let mut cmd = fleet.cli(&["status", "--watch", "--interval", "0.1", "--json"]);
        if !alias.is_empty() {
            cmd.arg(alias).arg("--fresh");
        }
        let mut child = cmd.stdout(Stdio::piped()).spawn_guarded();
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        (child, lines)
    });
    let mut observe = |mib: u64, sessions| {
        let start = Instant::now();
        for (i, (_, lines)) in watches.iter_mut().enumerate() {
            loop {
                let frame: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
                assert!(
                    frame["errors"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .all(|e| e["code"] != "daemon_error"),
                    "{frame}"
                );
                let servers = frame["data"]["servers"].as_array().unwrap();
                assert_eq!(servers.len(), i + 1);
                if servers[0]["memory"]["total_mib"] == mib {
                    break;
                }
                assert!(start.elapsed() < Duration::from_secs(5));
            }
        }
        let frame = dashboard.next_frame().unwrap();
        assert_eq!(frame.hosts[0].ram.total_mib, Some(mib));
        assert_eq!(frame.hosts[0].gpus[0].memory_history.len(), 1);
        assert_eq!(fleet.sessions("train"), sessions);
        assert_eq!(fleet.sessions("eval"), sessions);
        assert_eq!(fleet.sessions("private"), sessions);
        assert!(!fleet.0.path().join("eval.overlap").exists());
    };
    observe(1024, 1);
    resident.kill().unwrap();
    resident.wait().unwrap();
    fleet.sample("train", 2048);
    fleet.sample("private", 2048);
    observe(2048, 2);
    fleet.frame("train", "");
    fleet.json(&["daemon", "restart"], 0);
    fleet.sample("train", 4096);
    fleet.sample("private", 4096);
    observe(4096, 3);
    for (mut child, _) in watches {
        child.kill().unwrap();
        child.wait().unwrap();
    }
}
