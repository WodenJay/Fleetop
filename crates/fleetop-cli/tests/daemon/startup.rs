use crate::child::SpawnGuarded;
use crate::support::Fleet;

#[test]
fn login_monitors_without_a_gui_and_shares_the_resident() {
    let fleet = Fleet::new();
    fleet.configure("Host train", r#"{"close":"quit"}"#);
    fleet.sample("train", 1024);
    let mut login = fleet.cli(&["--autostart"]).spawn_guarded();
    fleet.wait_for("train-1024");
    assert_eq!(
        fleet.json(&["daemon", "start"], 0)["data"]["pid"],
        login.id()
    );
    fleet.sample("train", 2048);
    fleet.wait_for("train-2048");
    assert_eq!(fleet.sessions("train"), 1);
    drop(fleet);
    assert!(login.wait().unwrap().success());
}

#[test]
fn automatic_start_is_an_os_preference_independent_of_window_close() {
    let fleet = Fleet::new();
    fleet.configure("", r#"{"close":"quit"}"#);
    fleet.json(&["daemon", "start"], 0);
    let connect = || {
        fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
            .unwrap()
            .unwrap()
    };
    assert!(!connect().autostart(None).unwrap());
    for _ in 0..2 {
        assert!(connect().autostart(Some(true)).unwrap());
    }
    fleet.json(&["daemon", "restart"], 0);
    assert!(connect().autostart(None).unwrap());
    assert!(!connect().autostart(Some(false)).unwrap());
}

#[test]
fn help_and_invalid_requests_never_start_monitoring() {
    let fleet = Fleet::new();
    for command in [
        &["status"][..],
        &["hide"],
        &["unhide"],
        &["reconnect"],
        &["daemon"],
        &["daemon", "status"],
        &["daemon", "start"],
        &["daemon", "restart"],
    ] {
        let short = fleet.cli(command).arg("-h").output().unwrap();
        let long = fleet.cli(command).arg("--help").output().unwrap();
        assert!(short.status.success() && long.status.success());
        assert_eq!(short.stdout, long.stdout);
        let help = String::from_utf8(short.stdout).unwrap();
        assert!(help.contains("Usage:") && help.contains("Examples:"));
    }
    let bad = fleet.json(&["status", "unknown", "missing", "--wrong"], 2);
    assert_eq!(bad["errors"].as_array().unwrap().len(), 3);
    fleet.configure("Host secret", "{broken");
    assert_eq!(fleet.json(&["daemon", "start"], 1)["status"], "error");
    assert_eq!(fleet.json(&["status"], 1)["status"], "error");
    assert_eq!(
        fleet.json(&["daemon", "status"], 0)["data"]["running"],
        false
    );
    assert_eq!(fleet.sessions("secret"), 0);
}

#[test]
fn restart_replaces_the_resident_and_reopens_committed_settings() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.sample("train", 1024);
    let first = fleet.json(&["daemon", "restart"], 0);
    fleet.json(&["status"], 0);
    let mut client = fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
        .unwrap()
        .unwrap();
    let mut frame = client.dashboard().next_frame().unwrap();
    frame.settings.organization.rename("train", "Training");
    let revision = client
        .commit(frame.settings_revision, frame.settings)
        .unwrap();
    let mut feed = client.dashboard();
    let run_id = feed.next_frame().unwrap().run_id;
    let second = fleet.json(&["daemon", "restart"], 0);
    assert_ne!(first["data"]["pid"], second["data"]["pid"]);
    fleet.json(&["status"], 0);
    let frame = feed.next_frame().unwrap();
    assert_eq!(
        frame.settings.organization.display_name("train"),
        "Training"
    );
    assert_ne!(frame.run_id, run_id);
    assert_ne!(frame.settings_revision, revision);
    assert!(client.commit(revision, frame.settings).is_err());
    assert_eq!(frame.hosts[0].gpus[0].memory_history.len(), 1);
    assert_eq!(fleet.sessions("train"), 2);
}

#[test]
fn inspection_does_not_launch_and_repeated_starts_share_one_resident() {
    let fleet = Fleet::new();
    let inspect = || fleet.json(&["daemon", "status"], 0)["data"].clone();
    assert_eq!(inspect()["running"], false);
    assert_eq!(inspect()["running"], false);
    let started = fleet.json(&["daemon", "start"], 0);
    assert_eq!(started["data"]["running"], true);
    let again = fleet.json(&["daemon", "start"], 0);
    assert_eq!(again["data"]["pid"], started["data"]["pid"]);
    let info = inspect();
    assert_eq!(info["running"], true);
    assert_eq!(info["version"], env!("CARGO_PKG_VERSION"));
    assert!(info["uptime_seconds"].is_number());
    assert_eq!(info["monitored"], 0);
    assert_eq!(info["connected"], 0);
    assert_eq!(info["reconnecting"], 0);
    assert_eq!(info["clients"], 1);
}
