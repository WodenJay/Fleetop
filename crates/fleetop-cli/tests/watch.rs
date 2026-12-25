#[path = "support/child.rs"]
mod child;
#[allow(
    dead_code,
    reason = "Each integration test binary uses a subset of the shared fixtures"
)]
mod support;
use child::SpawnGuarded;
use serde_json::Value;
use std::{
    io::{BufRead, BufReader},
    process::Stdio,
    time::{Duration, Instant},
};
use support::Fleet;

#[test]
fn shared_edits_change_a_watch_and_survive_unattended_alert_delivery() {
    let fleet = Fleet::new();
    fleet.configure("Host train", r#"{"alert_sound":"glass"}"#);
    let sample = "@fleetop:gpu
0,H100,0,80,81920
@fleetop:gpu-status 0
@fleetop:process
gpu 0
job 0 42 80
ps 42 lee 1 30
args 42 1 586f7267003a3000
@fleetop:source amd
0,MI250X,0,-,65536
@fleetop:gpu-status 0
@fleetop:process
@fleetop:end";
    fleet.frame("train", sample);
    fleet.json(&["group", "create", "Lab"], 0);
    let fixed = fleet.json(&["alert", "add", "train", "--vendor", "amd"], 0);
    let dynamic = fleet.json(
        &[
            "alert",
            "add",
            "--group",
            "Lab",
            "--model",
            "H100",
            "--min-memory",
            "79GiB",
        ],
        0,
    );
    {
        let mut watch = fleet
            .cli(&[
                "free",
                "--group",
                "Lab",
                "--model",
                "H100",
                "--min-memory",
                "79GiB",
                "--watch",
                "--interval",
                "0.05",
                "--timeout",
                "1",
                "--json",
            ])
            .stdout(Stdio::piped())
            .spawn_guarded();
        let mut frames = BufReader::new(watch.stdout.take().unwrap())
            .lines()
            .map(|line| serde_json::from_str::<Value>(&line.unwrap()).unwrap());
        assert_eq!(
            frames.next().unwrap()["data"]["servers"],
            serde_json::json!([])
        );
        let mut gui = fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
            .unwrap()
            .unwrap();
        let mut draft = gui.dashboard().next_frame().unwrap();
        draft.settings.organization.set_note("train", "draft", 100);
        fleet.json(&["note", "set", "train", "reserved"], 0);
        assert!(gui.commit(draft.settings_revision, draft.settings).is_err());
        fleet.json(&["group", "move", "Lab", "train"], 0);
        fleet.json(&["ignore", "train", "42"], 0);
        let matched = frames
            .take(100)
            .find(|f| f["data"]["servers"][0]["alias"] == "train")
            .expect("watch missed group membership or Ignore rule");
        assert_eq!(
            matched["data"]["servers"][0]["vendors"],
            serde_json::json!({"nvidia":["0"]})
        );
        let mut dashboard = gui.dashboard();
        let shared = dashboard.next_frame().unwrap();
        assert_eq!(
            shared.settings.organization.note("train").unwrap().text,
            "reserved"
        );
        assert_eq!(shared.hosts[0].free_gpus(), 1);
        fleet.frame("train", &sample.replace("1 30", "1 31"));
        assert!(
            dashboard
                .next_frame()
                .unwrap()
                .alerts
                .iter()
                .all(|a| a.triggered.is_none())
        );
    }
    // The status request itself is the last connection.
    let start = Instant::now();
    while fleet.json(&["daemon", "status"], 0)["data"]["clients"] != 1 {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(20));
    }
    fleet.frame("train", &sample.replace("1 30", "1 32"));
    fleet.wait_for("notifications");
    assert_eq!(fleet.sessions("train"), 1);
    fleet.json(&["daemon", "restart"], 0);
    let alerts = fleet.json(&["alert", "list"], 0);
    let records = &alerts["data"]["alerts"];
    assert_eq!(records[0], fixed["data"]);
    assert_eq!(records[1]["id"], dynamic["data"]["id"]);
    assert_eq!(
        records[1]["triggered"]["devices"],
        serde_json::json!([{"vendor":"nvidia","id":"0"}])
    );
    assert_eq!(
        fleet.json(&["note", "get", "train"], 0)["data"]["text"],
        "reserved"
    );
    assert_eq!(
        std::fs::read_to_string(fleet.0.path().join("notifications")).unwrap(),
        "train Glass\n"
    );
}

#[test]
fn nested_includes_update_inventory_and_live_scopes() {
    use std::fs;
    let fleet = Fleet::new();
    fleet.configure(
        "Host train",
        r#"{"groups":[{"name":"Lab","aliases":["eval","private"]}],"hidden":["private"]}"#,
    );
    let system = fleet.0.path().join("system");
    fs::create_dir(&system).unwrap();
    fs::write(system.join("ssh_config"), "Include nested").unwrap();
    fs::write(system.join("nested"), "Include *.conf").unwrap();
    let included = system.join("lab.conf");
    fleet.sample("train", 1024);
    fleet.sample("eval", 2048);
    fleet.json(&["status"], 0);
    let mut client = fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
        .unwrap()
        .unwrap();
    let mut watch = client.subscribe(vec![]);
    assert_eq!(watch.next_status().unwrap().servers.len(), 1);
    let mut second = fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
        .unwrap()
        .unwrap();
    let mut options = fleetop_core::daemon::StatusOptions::default();
    options.scope.groups.push("Lab".into());
    let mut lab = second.subscribe(vec![]).with_options(options);
    assert!(lab.next_status().unwrap().servers.is_empty());
    fleet.json(&["group", "rename", "Lab", "Team"], 0);
    fs::write(&included, "Host eval private").unwrap();
    fleet.wait_for("eval-2048");
    assert_eq!(
        fleet.json(&["hosts"], 0)["data"].as_array().unwrap().len(),
        3
    );
    let frame = watch.refresh().unwrap();
    assert_eq!(frame.servers.len(), 2);
    assert_eq!(frame.servers[1].alias, "eval");
    assert_eq!(fleet.sessions("private"), 0);
    let group = lab.refresh().unwrap();
    assert_eq!(group.servers.len(), 1);
    assert_eq!(group.servers[0].alias, "eval");
    assert!(group.groups.contains_key("Team"));
    fs::remove_file(included).unwrap();
    assert_eq!(
        fleet.json(&["hosts"], 0)["data"].as_array().unwrap().len(),
        1
    );
    assert_eq!(watch.refresh().unwrap().servers.len(), 1);
    assert!(lab.refresh().unwrap().servers.is_empty());
    assert_eq!(fleet.sessions("train"), 1);
    assert_eq!(fleet.sessions("eval"), 1);
}

#[test]
fn metric_deadline_includes_rediscovery_and_preserves_fast_peers() {
    use std::fs;
    let fleet = Fleet::new();
    fleet.configure("Host stable slow", "{}");
    fleet.sample("stable", 4096);
    fleet.sample("slow", 1024);
    fleet.json(&["status"], 0);
    fs::write(fleet.0.path().join("slow.slow"), "").unwrap();
    fs::write(
        fleet.0.path().join(".ssh/config"),
        "Host stable slow\n# edit",
    )
    .unwrap();
    let start = Instant::now();
    let report = fleet.json(&["status", "stable", "slow", "--timeout", "0.4"], 3);
    assert!(start.elapsed() < Duration::from_millis(1500));
    assert_eq!(report["errors"][0]["code"], "timeout");
    assert_eq!(report["errors"][0]["alias"], "slow");
    assert_eq!(report["data"]["summary"]["online"], 1);
}

#[test]
fn unresolved_retarget_discards_evidence_and_retries_without_another_edit() {
    use std::fs;
    let fleet = Fleet::new();
    fleet.configure("Include *.conf\nHost stable", "{}");
    let config = fleet.0.path().join(".ssh/train.conf");
    fs::write(&config, "Host train\nhostname old").unwrap();
    fleet.sample("train", 1024);
    fleet.sample("stable", 2048);
    fleet
        .cli(&["daemon", "start"])
        .env("FLEETOP_TEST_RETRY_MS", "750")
        .output()
        .unwrap();
    fleet.json(&["status"], 0);
    let failure = fleet.0.path().join("train.unresolved");
    let slow = fleet.0.path().join("train.slow");
    fs::write(&slow, "").unwrap();
    fs::write(&failure, "").unwrap();
    fs::write(config, "Host train\nhostname new").unwrap();
    fleet.json(&["hosts", "train"], 0);
    fleet.sample("train", 3072);
    fleet.wait_for("train-3072");
    let failed = fleet.json(&["status", "train"], 1);
    assert!(failed["data"]["servers"][0]["age_seconds"].is_null());
    fs::remove_file(slow).unwrap();
    fleet.sample("train", 4096);
    fs::remove_file(failure).unwrap();
    fleet.wait_for("train-4096");
    fleet.json(&["status", "train"], 0);
    assert_eq!(fleet.sessions("train"), 2);
    assert_eq!(fleet.sessions("stable"), 1);
}

#[test]
fn retarget_drops_history_without_restarting_neighbors() {
    use std::fs;
    let fleet = Fleet::new();
    fleet.configure(
        "Include *.conf\nHost stable offline",
        r#"{"names":{"train":"Lab"},"pins":["train"]}"#,
    );
    let config = fleet.0.path().join(".ssh/train.conf");
    fs::write(&config, "Host train\nhostname old").unwrap();
    fleet.sample("train", 1024);
    fleet.sample("stable", 4096);
    fleet
        .cli(&["daemon", "start"])
        .env("FLEETOP_TEST_RETRY_MS", "50")
        .output()
        .unwrap();
    fleet.json(&["status", "train"], 0);
    let mut client = fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
        .unwrap()
        .unwrap();
    let mut feed = client.dashboard();
    let mut train = || {
        let frame = feed.next_frame().unwrap();
        frame
            .hosts
            .into_iter()
            .find(|s| s.alias == "train")
            .unwrap()
    };
    let first = train();
    assert_eq!(first.ram.total_mib, Some(1024));
    let mut alerts = fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
        .unwrap()
        .unwrap();
    alerts.set_alert("train", true).unwrap();
    fleet.sample("train", 2048);
    let mut confirmation = fleetop_core::model::Confirmation::default();
    let mut before = train();
    let start = Instant::now();
    while before.ram.total_mib != Some(2048) {
        assert!(start.elapsed() < Duration::from_secs(5));
        before = train();
    }
    assert_eq!(before.cpu_history.len(), 2);
    assert!(!confirmation.observe(Some(&before)));
    std::thread::sleep(Duration::from_millis(1100));
    assert_eq!(fleet.sessions("offline"), 3);
    assert_eq!(
        fs::read_to_string(fleet.0.path().join("stable.resolutions"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    let config_row = || fleet.json(&["hosts", "train"], 0)["data"][0].clone();
    for options in ["hostname new", "hostname new\nuser bob"] {
        if options.contains("bob") {
            fs::write(fleet.0.path().join("train.slow"), "").unwrap();
        }
        fs::write(&config, format!("Host train\n{options}")).unwrap();
        let row = config_row();
        if options.contains("bob") {
            // The old collector writes during the check, before its replacement starts.
            fleet.sample("train", 3072);
            fleet.wait_for("train-3072");
            assert_eq!(fleet.sessions("train"), 2);
        }
        assert_eq!(row["display_name"], "Lab");
        assert_eq!(row["pinned"], true);
        fleet.json(&["status", "train"], 0);
        let current = train();
        assert!(!confirmation.observe(Some(&current)));
        assert!(alerts.dashboard().next_frame().unwrap().alerts[0].armed("train"));
        assert_eq!(current.cpu_history.len(), 1);
        assert_eq!(current.gpus[0].memory_history.len(), 1);
        assert_eq!(
            current.ssh_user,
            if options.contains("bob") {
                "bob"
            } else {
                "lee"
            }
        );
    }
    // A sample can arrive while SSH is checking an unchanged destination.
    fs::write(&config, "Host train\nhostname new\nuser bob\n# comment").unwrap();
    config_row();
    fleet.sample("train", 4096);
    fleet.wait_for("notifications");
    assert_eq!(fleet.sessions("train"), 3);
    assert!(!fleet.0.path().join("train.overlap").exists());
    assert_eq!(fleet.sessions("stable"), 1);
    assert_eq!(fleet.sessions("offline"), 3);
}

#[test]
fn explicit_watch_keeps_hidden_alias_until_ssh_removal() {
    let fleet = Fleet::new();
    fleet.configure("Host train eval", "{}");
    fleet.sample("train", 1024);
    fleet.sample("eval", 2048);
    let mut watch = fleet
        .cli(&[
            "status",
            "train",
            "eval",
            "--watch",
            "--json",
            "--interval",
            "0.2",
            "--count",
            "18",
        ])
        .env("FLEETOP_TEST_STREAM", "1")
        .stdout(Stdio::piped())
        .spawn_guarded();
    let mut frames = BufReader::new(watch.stdout.take().unwrap())
        .lines()
        .map(|line| serde_json::from_str::<Value>(&line.unwrap()).unwrap());
    assert_eq!(frames.next().unwrap()["status"], "success");
    fleet.json(&["hide", "eval"], 0);
    assert_eq!(
        fleet.json(&["status"], 0)["data"]["servers"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        frames.next().unwrap()["data"]["servers"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let config = fleet.0.path().join(".ssh/config");
    std::fs::write(&config, "Host train").unwrap();
    fleet.json(&["hosts"], 0);
    let removed = frames.find(|frame| frame["status"] == "partial").unwrap();
    assert_eq!(removed["errors"][0]["alias"], "eval");
    assert_eq!(removed["errors"][0]["code"], "alias_removed");
    assert_eq!(removed["data"]["servers"].as_array().unwrap().len(), 1);
    std::fs::write(config, "Host train eval").unwrap();
    fleet.json(&["hosts"], 0);
    assert_eq!(frames.last().unwrap()["status"], "partial");
    assert_eq!(watch.wait().unwrap().code(), Some(3));
    assert_eq!(fleet.sessions("eval"), 1);
    assert_eq!(fleet.sessions("train"), 1);
}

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

#[test]
fn fresh_watch_never_reuses_a_sample_from_before_its_timeout() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.sample("train", 1024);
    fleet.json(&["status"], 0);
    let output = fleet
        .cli(&[
            "status",
            "--watch",
            "--fresh",
            "--timeout",
            "0.1",
            "--count",
            "2",
            "--interval",
            "0.05",
            "--json",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let text = String::from_utf8(output.stdout).unwrap();
    assert_eq!(text.lines().count(), 2);
    for line in text.lines() {
        let frame: Value = serde_json::from_str(line).unwrap();
        assert_eq!(frame["data"]["summary"]["online"], 0);
        assert_eq!(frame["errors"][0]["code"], "timeout");
    }
    assert_eq!(fleet.sessions("train"), 1);
}

#[test]
fn independent_watches_repeat_complete_frames_and_share_collection() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.sample("train", 1024);
    let mut slow = fleet
        .cli(&["status", "--watch", "--count", "2", "--json"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn_guarded();
    let mut lines = BufReader::new(slow.stdout.take().unwrap()).lines();
    let mut read = || serde_json::from_str::<Value>(&lines.next().unwrap().unwrap()).unwrap();
    let first = read();
    let start = Instant::now();
    assert_eq!(first["data"]["servers"][0]["memory"]["total_mib"], 1024);
    let fast = fleet
        .cli(&["status", "--watch", "--interval=0.05", "--count", "3"])
        .output()
        .unwrap();
    assert!(fast.status.success() && fast.stderr.is_empty());
    let text = String::from_utf8(fast.stdout).unwrap();
    assert!(!text.contains('\x1b'));
    for field in ["Alias", "train", "1 online", "1 free"] {
        assert_eq!(text.matches(field).count(), 3, "{text}");
    }
    assert!(start.elapsed() >= Duration::from_millis(90));
    fleet.sample("train", 2048);
    let second = read();
    assert!(start.elapsed() >= Duration::from_millis(850));
    assert_eq!(second["data"]["servers"][0]["memory"]["total_mib"], 2048);
    assert_eq!(second["data"]["summary"]["online"], 1);
    assert!(lines.next().is_none());
    let result = slow.wait_with_output().unwrap();
    assert!(result.status.success() && result.stderr.is_empty());
    assert_eq!(fleet.sessions("train"), 1);
}

#[test]
fn a_closed_reader_ends_only_its_watch_without_a_panic() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.sample("train", 1024);
    for format in ["--json", "--wide"] {
        let mut watch = fleet
            .cli(&[
                "status",
                "--watch",
                "--count",
                "5",
                "--interval",
                "0.05",
                format,
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn_guarded();
        let first = BufReader::new(watch.stdout.take().unwrap())
            .lines()
            .next()
            .unwrap()
            .unwrap();
        assert!(!first.is_empty());
        let output = watch.wait_with_output().unwrap();
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{output:?}"
        );
    }
    assert_eq!(fleet.json(&["daemon", "status"], 0)["data"]["connected"], 1);
    assert_eq!(fleet.sessions("train"), 1);
}

#[test]
fn watch_follows_ssh_recovery_but_does_not_revive_exhausted_servers() {
    let fleet = Fleet::new();
    fleet.configure("Host train offline", "{}");
    fleet.sample("train", 1024);
    let mut watch = fleet
        .cli(&[
            "status",
            "--watch",
            "--json",
            "--interval",
            "0.05",
            "--count",
            "35",
        ])
        .env("FLEETOP_TEST_RETRY_MS", "300")
        .env("FLEETOP_TEST_STREAM", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn_guarded();
    let mut frames = BufReader::new(watch.stdout.take().unwrap())
        .lines()
        .map(|line| serde_json::from_str::<Value>(&line.unwrap()).unwrap());
    let first = frames.next().unwrap();
    assert_eq!(first["status"], "partial");
    fleet.frame("train", "disconnect");
    let outage = frames.find(|f| f["status"] == "error").unwrap();
    assert_eq!(outage["data"]["summary"]["online"], 0);
    fleet.sample("train", 4096);
    let recovered = frames.last().unwrap();
    assert_eq!(recovered["status"], "partial");
    assert_eq!(recovered["data"]["servers"][0]["memory"]["total_mib"], 4096);
    assert_eq!(recovered["data"]["servers"][1]["retries_exhausted"], true);
    let output = watch.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(3));
    assert!(output.stderr.is_empty());
    assert_eq!(fleet.sessions("train"), 2);
    assert_eq!(fleet.sessions("offline"), 3);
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
    let mut other = fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
        .unwrap()
        .unwrap();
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

#[test]
fn watch_reports_invalid_inputs_and_mode_conflicts_together() {
    let fleet = Fleet::new();
    let result = fleet.json(
        &["status", "--interval", "NaN", "--count", "0", "missing"],
        2,
    );
    let messages = result["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["message"].as_str().unwrap())
        .collect::<Vec<_>>();
    for option in ["--interval", "--count"] {
        assert!(
            messages
                .iter()
                .any(|m| m.contains(option) && m.contains("--watch")),
            "{messages:?}"
        );
        assert!(
            messages
                .iter()
                .any(|m| m.contains(option) && m.contains("positive"))
        );
    }
    assert!(messages.iter().any(|m| m.contains("missing")));
    assert_eq!(
        fleet.json(&["daemon", "status"], 0)["data"]["running"],
        false
    );
}
