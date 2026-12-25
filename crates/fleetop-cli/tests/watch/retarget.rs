use crate::support::Fleet;
use std::time::{Duration, Instant};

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
