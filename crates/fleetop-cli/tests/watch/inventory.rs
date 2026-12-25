use crate::child::SpawnGuarded;
use crate::support::Fleet;
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::process::Stdio;
use std::time::{Duration, Instant};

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
