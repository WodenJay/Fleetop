#[path = "support/child.rs"]
mod child;
mod support;
use child::SpawnGuarded;
use support::Fleet;

#[test]
fn interrupted_test_runner_releases_its_resident_and_home() {
    const NAME: &str = "interrupted_test_runner_releases_its_resident_and_home";
    if std::env::var_os("FLEETOP_TEST_ABRUPT_EXIT").is_some()
        && std::env::args().skip(1).eq(["--exact", NAME])
    {
        let fleet = Fleet::new();
        fleet.configure("Host train", "{}");
        fleet.sample("train", 1024);
        fleet.json(&["status"], 0);
        std::process::exit(0);
    }

    let owner = support::Home::new();
    let run = tempfile::tempdir_in(owner.path()).unwrap();
    let status = support::command(std::env::current_exe().unwrap())
        .args(["--exact", NAME])
        .env("FLEETOP_TEST_ABRUPT_EXIT", "1")
        .env("TMPDIR", run.path())
        .env("TMP", run.path())
        .env("TEMP", run.path())
        .status()
        .unwrap();
    assert!(status.success());
    let start = std::time::Instant::now();
    while std::fs::read_dir(run.path()).unwrap().next().is_some() {
        assert!(
            start.elapsed().as_secs() < 5,
            "interrupted test left a fixture"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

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
fn alert_help_and_invalid_targets_do_not_start_monitoring() {
    let fleet = Fleet::new();
    fleet.configure("Host secret train", r#"{"hidden":["secret"]}"#);
    for action in ["list", "add", "remove"] {
        let help = fleet.cli(&["alert", action, "-h"]).output().unwrap();
        assert!(help.status.success());
        assert!(String::from_utf8(help.stdout).unwrap().contains("--json"));
    }
    let errors = fleet.json(&["alert", "add", "train", "secret", "--bad", "extra"], 2);
    assert_eq!(errors["errors"].as_array().unwrap().len(), 3);
    let invalid = fleet.json(
        &[
            "alert",
            "add",
            "train",
            "--vendor",
            "bad",
            "--model",
            " ",
            "--min-count",
            "0",
            "--min-memory",
            "64",
        ],
        2,
    );
    assert_eq!(invalid["errors"].as_array().unwrap().len(), 4);
    let unsupported = fleet.json(&["alert", "add", "--search", "missing", "--pinned"], 2);
    assert_eq!(
        unsupported["errors"][0]["message"],
        "Unexpected option: --search"
    );
    assert_eq!(
        unsupported["errors"][1]["message"],
        "Unexpected option: --pinned"
    );
    assert_eq!(unsupported["errors"][2]["alias"], "missing");
    let hidden = fleet.json(&["alert", "add", "secret"], 2);
    assert!(
        hidden["errors"][0]["message"]
            .as_str()
            .unwrap()
            .contains("unhide")
    );
    fleet.json(&["alert", "add", "missing"], 2);
    assert_eq!(
        fleet.json(&["daemon", "status"], 0)["data"]["running"],
        false
    );
    assert_eq!(fleet.sessions("secret"), 0);
}

#[test]
fn dynamic_alerts_only_count_live_samples_during_membership() {
    let fleet = Fleet::new();
    fleet.configure("Include *.conf\nHost stable", "{}");
    fleet.json(&["group", "create", "Lab"], 0);
    fleet.json(&["alert", "add", "stable"], 0);
    fleet.json(&["alert", "add", "--model", "H100"], 0);
    fleet.json(
        &["alert", "add", "--group", "Lab", "--min-memory", "64GiB"],
        0,
    );
    let config = fleet.0.path().join(".ssh/train.conf");
    std::fs::write(&config, "Host train\nhostname old").unwrap();
    fleet.json(&["hosts", "train"], 0);
    let mut client = fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
        .unwrap()
        .unwrap();
    let mut feed = client.dashboard();
    let mut sample = |mib| {
        fleet.sample("train", mib);
        let start = std::time::Instant::now();
        loop {
            let frame = feed.next_frame().unwrap();
            if frame
                .hosts
                .iter()
                .any(|h| h.alias == "train" && h.ram.total_mib == Some(mib))
            {
                assert!(frame.alerts[0].armed("stable"));
                return frame.alerts;
            }
            assert!(start.elapsed().as_secs() < 5);
        }
    };
    sample(1000);
    fleet.json(&["pin", "train"], 0);
    fleet.json(&["group", "move", "Lab", "train"], 0);
    let alerts = sample(1001);
    assert_eq!(alerts[1].triggered.as_ref().unwrap().alias, "train");
    assert!(alerts[2].triggered.is_none());
    fleet.json(&["group", "move", "Hosts", "train"], 0);
    fleet.json(&["group", "move", "Lab", "train"], 0);
    assert!(sample(1002)[2].triggered.is_none());
    fleet.json(&["hide", "train"], 0);
    std::fs::remove_file(fleet.0.path().join("train.sample")).unwrap();
    fleet.json(&["unhide", "train"], 0);
    assert!(sample(1003)[2].triggered.is_none());
    std::fs::remove_file(fleet.0.path().join("train.sample")).unwrap();
    std::fs::write(config, "Host train\nhostname new").unwrap();
    fleet.json(&["hosts", "train"], 0);
    assert!(sample(1004)[2].triggered.is_none());
    assert_eq!(sample(1005)[2].triggered.as_ref().unwrap().alias, "train");
}

#[test]
fn dynamic_alerts_keep_their_scope_across_restart_and_group_edits() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.json(&["group", "create", "Lab"], 0);
    fleet.json(&["alert", "add", "--group", "missing"], 2);
    fleet.json(&["alert", "add", "--group", "Lab", "train"], 2);
    fleet.json(&["alert", "add", "--group", "Lab", "--group", "Hosts"], 2);
    assert_eq!(
        fleet.json(&["daemon", "status"], 0)["data"]["running"],
        false
    );
    let group = fleet.json(&["alert", "add", "--group", "Lab"], 0);
    let all = fleet.json(&["alert", "add"], 0);
    let fixed = fleet.json(&["alert", "add", "train"], 0);
    fleet.json(&["group", "rename", "Lab", "Training"], 0);
    fleet.json(&["daemon", "restart"], 0);
    let renamed = fleet.json(&["alert", "add", "--group", "Training"], 0);
    assert_eq!(renamed["data"]["id"], group["data"]["id"]);
    assert_eq!(renamed["data"]["targets"]["group"], "Training");
    assert_eq!(all["data"]["targets"], "all_visible");
    let text = String::from_utf8(fleet.cli(&["alert", "list"]).output().unwrap().stdout).unwrap();
    for label in ["Group: Training", "All visible hosts", "Fixed: train"] {
        assert!(text.contains(label), "{text}");
    }
    fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
        .unwrap()
        .unwrap()
        .shutdown()
        .unwrap();
    fleet.json(&["group", "remove", "Training"], 0);
    assert_eq!(
        fleet.json(&["alert", "list"], 0)["data"]["alerts"],
        serde_json::json!([all["data"], fixed["data"]])
    );
}

#[test]
fn fixed_alert_keeps_one_id_through_reorganization_and_hiding() {
    let fleet = Fleet::new();
    fleet.configure("Host train eval spare", "{}");
    let add = fleet.json(&["alert", "add", "train", "eval", "train"], 0);
    let id = add["data"]["id"].as_str().unwrap();
    assert_eq!(
        fleet.json(&["alert", "add", "eval", "train"], 0)["data"]["id"],
        id
    );
    fleet.json(&["group", "create", "Lab"], 0);
    fleet.json(&["group", "move", "Lab", "train", "spare"], 0);
    fleet.json(&["daemon", "restart"], 0);
    let mut desktop = fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
        .unwrap()
        .unwrap();
    assert!(
        desktop
            .set_fixed_alert(vec!["train".into(), "missing".into()], true)
            .is_err()
    );
    let mut feed = desktop.dashboard();
    let alerts = feed.next_frame().unwrap().alerts;
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].id, id);
    assert_eq!(
        alerts[0].targets,
        fleetop_core::daemon::AlertTarget::Fixed(vec!["eval".into(), "train".into()])
    );
    fleet.json(&["hide", "eval"], 0);
    fleet.json(&["unhide", "eval"], 0);
    let remaining = feed.next_frame().unwrap().alerts;
    assert_eq!(remaining[0].id, id);
    assert!(remaining[0].armed("train"));
    fleet.json(&["hide", "train"], 0);
    fleet.json(&["unhide", "train"], 0);
    assert!(feed.next_frame().unwrap().alerts.is_empty());
    let joint = desktop
        .set_fixed_alert(vec!["train".into(), "eval".into()], true)
        .unwrap()
        .unwrap();
    fleet.json(&["alert", "remove", &joint.id], 0);
    assert!(desktop.dashboard().next_frame().unwrap().alerts.is_empty());
}

#[test]
fn desktop_registration_can_be_listed_and_canceled_by_id() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.json(&["daemon", "start"], 0);
    let mut desktop = fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
        .unwrap()
        .unwrap();
    desktop.set_alert("train", true).unwrap();
    let mut feed = desktop.dashboard();
    let waiting = feed.next_frame().unwrap().alerts.remove(0);
    let list = fleet.json(&["alert", "list"], 0);
    let row = &list["data"]["alerts"][0];
    assert_eq!(row["id"], waiting.id);
    assert_eq!(row["targets"], serde_json::json!(["train"]));
    assert_eq!(row["condition"], "any_free");
    assert_eq!(row["state"], "waiting");
    fleet.json(&["alert", "remove", &waiting.id], 0);
    assert!(feed.next_frame().unwrap().alerts.is_empty());
    fleet.json(&["daemon", "restart"], 0);
    assert_eq!(
        fleet.json(&["alert", "list"], 0)["data"]["alerts"],
        serde_json::json!([])
    );
    fleet.json(&["alert", "remove", &waiting.id], 2);
}

#[test]
fn simple_reminder_and_vendor_conditions_confirm_independently() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    let amd = fleet.json(&["alert", "add", "train", "--vendor", "amd"], 0);
    let mut desktop = fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
        .unwrap()
        .unwrap();
    desktop.set_alert("train", true).unwrap();
    let mut feed = desktop.dashboard();
    assert_eq!(feed.next_frame().unwrap().alerts.len(), 2);
    fleet.sample("train", 1024);
    assert!(
        feed.next_frame()
            .unwrap()
            .alerts
            .iter()
            .all(|a| a.triggered.is_none())
    );
    fleet.sample("train", 2048);
    let alerts = feed.next_frame().unwrap().alerts;
    assert_eq!(alerts[0].id, amd["data"]["id"]);
    assert!(alerts[0].triggered.is_none());
    assert!(alerts[1].triggered.is_some());
}

#[test]
fn joint_alert_requires_consecutive_evidence_on_one_server_and_delivers_once() {
    let fleet = Fleet::new();
    fleet.configure("Host train eval", r#"{"alert_sound":"glass"}"#);
    let added = fleet.json(&["alert", "add", "train", "eval"], 0);
    let connect = || {
        fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
            .unwrap()
            .unwrap()
    };
    {
        let mut desktop = connect();
        let mut feed = desktop.dashboard();
        feed.next_frame().unwrap();
        for (alias, free) in [
            ("train", true),
            ("eval", false),
            ("train", false),
            ("eval", true),
            ("train", true),
        ] {
            if free {
                fleet.sample(alias, 1024);
            } else {
                fleet.frame(alias, "@fleetop:gpu\n0,H100,90,0,81920\n@fleetop:gpu-status 0\n@fleetop:process\ngpu 0\n@fleetop:end");
            }
            assert!(feed.next_frame().unwrap().alerts[0].triggered.is_none());
        }
    }
    fleet.sample("train", 2048);
    fleet.sample("eval", 2048);
    fleet.wait_for("notifications");
    let mut reopened = connect();
    let mut feed = reopened.dashboard();
    let mut frame = feed.next_frame().unwrap();
    while frame
        .hosts
        .iter()
        .any(|host| host.ram.total_mib != Some(2048))
    {
        frame = feed.next_frame().unwrap();
    }
    assert_eq!(frame.alerts.len(), 1);
    assert_eq!(frame.alerts[0].id, added["data"]["id"]);
    let winner = frame.alerts[0].triggered.as_ref().unwrap();
    assert!(matches!(winner.alias.as_str(), "train" | "eval"));
    assert!(!winner.at.is_empty());
    assert_eq!(winner.devices.len(), 1);
    assert_eq!(winner.devices[0].id, "0");
    assert_eq!(
        std::fs::read_to_string(fleet.0.path().join("notifications")).unwrap(),
        format!("{} Glass\n", winner.alias)
    );
}

#[test]
fn alert_survives_restart_and_fires_once_without_clients() {
    let fleet = Fleet::new();
    fleet.configure("Host train", r#"{"alert_sound":"glass"}"#);
    let connect = || {
        fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
            .unwrap()
            .unwrap()
    };
    let added = fleet.json(&["alert", "add", "train"], 0);
    assert_eq!(added["data"]["state"], "waiting");
    assert_eq!(
        fleet.json(&["alert", "add", "train"], 0)["data"],
        added["data"]
    );
    fleet.sample("train", 1024);
    let first = connect().status(&[]).unwrap();
    assert_eq!(
        first.servers[0].last_sample_at,
        connect().status(&[]).unwrap().servers[0].last_sample_at
    );
    {
        let mut watcher = connect();
        let mut query = fleetop_core::daemon::StatusOptions::default();
        query.filter.search = Some("no-match".into());
        let mut filtered = watcher.subscribe(vec![]).with_options(query);
        assert!(filtered.next_status().unwrap().servers.is_empty());
        assert!(filtered.refresh().unwrap().servers.is_empty());
    }
    let pending = connect().dashboard().next_frame().unwrap().alerts.remove(0);
    assert_eq!(added["data"]["id"], pending.id);
    assert!(pending.triggered.is_none());
    connect().shutdown().unwrap();
    fleet.json(&["status"], 0);
    let mut client = connect();
    let mut feed = client.dashboard();
    assert!(feed.next_frame().unwrap().alerts[0].triggered.is_none());
    fleet.frame(
        "train",
        "@fleetop:gpu\n0,H100,0,0,81920\n@fleetop:gpu-status 0\n@fleetop:end",
    );
    let incomplete = feed.next_frame().unwrap();
    assert!(!incomplete.hosts[0].gpus[0].processes_complete);
    fleet.sample("train", 2048);
    assert!(feed.next_frame().unwrap().alerts[0].triggered.is_none());
    // An abandoned frame breaks the streak even if the stream immediately resumes.
    fleet.frame("train", "@fleetop:gpu\n@fleetop:gpu\n2,H100,0,0,81920\n@fleetop:gpu-status 0\n@fleetop:process\ngpu 2\n@fleetop:end");
    assert!(feed.next_frame().unwrap().alerts[0].triggered.is_none());
    drop(client);
    fleet.frame("train", "@fleetop:gpu\n@fleetop:source amd\n7,MI250X,0,20,64000,-,die-a\n@fleetop:gpu-status 0\n@fleetop:process\ngpu 7\n@fleetop:end");
    fleet.wait_for("notifications");
    let alerts = connect().dashboard().next_frame().unwrap().alerts;
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].id, pending.id);
    let trigger = alerts[0].triggered.as_ref().unwrap();
    assert_eq!(trigger.alias, "train");
    assert!(!trigger.at.is_empty());
    assert_eq!(trigger.devices.len(), 1);
    assert_eq!(trigger.devices[0].vendor, fleetop_core::model::Vendor::Amd);
    assert_eq!(trigger.devices[0].id, "7");
    connect().shutdown().unwrap();
    let completed = fleet.json(&["alert", "list"], 0);
    let row = &completed["data"]["alerts"][0];
    assert_eq!(row["state"], "triggered");
    assert_eq!(row["triggered"], serde_json::json!(trigger));
    let text = String::from_utf8(fleet.cli(&["alert", "list"]).output().unwrap().stdout).unwrap();
    for field in [&pending.id[..], "Triggered", "train", "AMD 7", &trigger.at] {
        assert!(text.contains(field), "{text}");
    }
    assert!(
        fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
            .unwrap()
            .is_none()
    );
    fleet.json(&["status"], 0);
    fleet.sample("train", 4096);
    fleet.wait_for("train-4096");
    assert_eq!(connect().dashboard().next_frame().unwrap().alerts, alerts);
    assert_eq!(
        std::fs::read_to_string(fleet.0.path().join("notifications"))
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["train Glass"]
    );
    connect().shutdown().unwrap();
    fleet.json(&["alert", "remove", &pending.id], 0);
    assert_eq!(
        fleet.json(&["daemon", "status"], 0)["data"]["running"],
        false
    );
    fleet.json(&["daemon", "start"], 0);
    assert!(
        connect()
            .dashboard()
            .next_frame()
            .unwrap()
            .alerts
            .is_empty()
    );
}

#[test]
fn notes_follow_aliases_before_and_during_monitoring() {
    let fleet = Fleet::new();
    fleet.configure("Host train twin", r#"{"hidden":["train","twin"],"names":{"train":"Lab"},"notes":{"train":{"text":"old","updated":123}}}"#);
    let set = |text| fleet.json(&["note", "set", "train", text], 0)["data"].clone();
    assert_eq!(set("old")["updated_at"], "1970-01-01T00:02:03Z");
    let note = set("  first\nsecond  ");
    assert_eq!(note["text"], "  first\nsecond  ");
    assert_eq!(fleet.json(&["note", "get", "train"], 0)["data"], note);
    let output = fleet.cli(&["note", "get", "train"]).output().unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains(note["updated_at"].as_str().unwrap()));
    assert!(text.ends_with("  first\nsecond  \n"));
    assert!(fleet.json(&["note", "get", "twin"], 0)["data"]["text"].is_null());
    assert_eq!(
        fleet.json(&["daemon", "status"], 0)["data"]["running"],
        false
    );
    fleet.json(&["daemon", "start"], 0);
    let mut client = fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
        .unwrap()
        .unwrap();
    let mut feed = client.dashboard();
    let before = feed.next_frame().unwrap();
    let draft = before.settings.organization.note("train").unwrap();
    assert_eq!(draft.text, "  first\nsecond  ");
    set("external");
    assert_eq!(
        feed.next_frame()
            .unwrap()
            .settings
            .organization
            .note("train")
            .unwrap()
            .text,
        "external"
    );
    assert!(set(" \n")["text"].is_null());
    set("again");
    assert!(fleet.json(&["note", "clear", "train"], 0)["data"]["updated_at"].is_null());
    let good = set("committed");
    let path = fleet.0.path().join("Fleetop/layout.json");
    std::fs::write(&path, "{broken").unwrap();
    let failed = fleet.json(&["note", "set", "train", "lost"], 1);
    assert_eq!(failed["status"], "error");
    assert_eq!(fleet.json(&["note", "get", "train"], 0)["data"], good);
    assert_eq!(std::fs::read_to_string(path).unwrap(), "{broken");
    assert_eq!(
        fleet.json(&["note", "get", "Lab", "--bad"], 2)["errors"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn layout_writes_preserve_alerts_but_hiding_cancels_them_even_offline() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    let connect = || {
        fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
            .unwrap()
            .unwrap()
    };
    fleet.json(&["daemon", "start"], 0);
    let mut client = connect();
    client.set_alert("train", true).unwrap();
    let layout = serde_json::json!({"alerts":[],"theme":"dark"});
    let revision = client.dashboard().next_frame().unwrap().settings_revision;
    client.commit_layout(revision, &layout).unwrap();
    client.save_preferences(&layout).unwrap();
    assert!(client.dashboard().next_frame().unwrap().alerts[0].armed("train"));
    client.set_alert("train", false).unwrap();
    assert!(client.dashboard().next_frame().unwrap().alerts.is_empty());
    for offline in [false, true] {
        connect().set_alert("train", true).unwrap();
        if offline {
            connect().shutdown().unwrap();
        }
        fleet.json(&["hide", "train"], 0);
        fleet.json(&["daemon", "start"], 0);
        assert!(connect().set_alert("train", true).is_err());
        fleet.json(&["unhide", "train"], 0);
        assert!(
            connect()
                .dashboard()
                .next_frame()
                .unwrap()
                .alerts
                .is_empty()
        );
    }
}

#[test]
fn visibility_batches_are_atomic_before_monitoring_and_shared_with_the_dashboard() {
    let fleet = Fleet::new();
    fleet.configure("Host train eval", r#"{"names":{"train":"Lab"},"pins":["train"],"notes":{"train":{"text":"keep","updated":1}}}"#);
    let bad = fleet.json(&["hide", "train", "missing", "--bad", "other"], 2);
    assert_eq!(bad["errors"].as_array().unwrap().len(), 3);
    assert_eq!(fleet.json(&["hosts"], 0)["data"][0]["hidden"], false);
    fleet.json(&["hide", "train", "eval"], 0);
    assert_eq!(
        fleet.json(&["daemon", "status"], 0)["data"]["running"],
        false
    );
    assert_eq!(
        fleet.json(&["status"], 0)["data"]["servers"],
        serde_json::json!([])
    );
    assert_eq!(fleet.sessions("train"), 0);
    let mut client = fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
        .unwrap()
        .unwrap();
    let mut feed = client.dashboard();
    assert!(feed.next_frame().unwrap().hosts.is_empty());
    fleet.json(&["unhide", "train"], 0);
    let mut frame = feed.next_frame().unwrap();
    assert_eq!(frame.hosts[0].alias, "train");
    let org = &mut frame.settings.organization;
    assert_eq!(org.display_name("train"), "Lab");
    assert!(org.pinned("train"));
    assert_eq!(org.note("train").unwrap().text, "keep");
    fleet.wait_for("train.sessions");
    org.hidden.insert("train".into());
    client
        .commit(frame.settings_revision, frame.settings)
        .unwrap();
    assert_eq!(fleet.json(&["hosts"], 0)["data"][0]["hidden"], true);
    wait_for_release(&fleet);
    assert_eq!(fleet.sessions("eval"), 0);
}

#[test]
fn hiding_keeps_explicit_watchers_until_the_last_subscription_ends() {
    let fleet = Fleet::new();
    fleet.configure("Host train eval", "{}");
    fleet.sample("train", 1024);
    fleet.sample("eval", 2048);
    fleet.json(&["status"], 0);
    let connect = || {
        fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
            .unwrap()
            .unwrap()
    };
    let mut a = connect();
    let mut b = connect();
    let mut first = a.subscribe(vec!["train".into()]);
    first.next_status().unwrap();
    fleet.json(&["hide", "train"], 0);
    assert_eq!(first.refresh().unwrap().servers.len(), 1);
    let mut second = b.subscribe(vec!["train".into()]);
    assert_eq!(second.next_status().unwrap().servers.len(), 1);
    drop(first);
    assert_eq!(a.dashboard().next_frame().unwrap().hosts.len(), 1);
    let grouped = fleet.json(&["ps", "--group", "Hosts"], 0);
    let jobs = grouped["data"]["jobs"].as_array().unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0]["alias"], "eval");
    assert_eq!(fleet.json(&["status"], 0)["data"]["summary"]["online"], 1);
    assert_eq!(
        fleet.json(&["status", "train"], 0)["data"]["summary"]["online"],
        1
    );
    fleet.sample("train", 4096);
    fleet.wait_for("train-4096");
    assert_eq!(second.refresh().unwrap().servers.len(), 1);
    assert_eq!(fleet.sessions("train"), 1);
    drop(second);
    wait_for_release(&fleet);
    assert_eq!(
        fleet.json(&["hosts", "train"], 0)["data"][0]["hidden"],
        true
    );
    fleet.json(&["status", "train"], 0);
    wait_for_release(&fleet);
    assert_eq!(fleet.sessions("train"), 2);
    assert_eq!(fleet.sessions("eval"), 1);
}

#[test]
fn interrupted_hidden_watch_releases_the_collector_before_the_first_sample() {
    let fleet = Fleet::new();
    fleet.configure("Host train", r#"{"hidden":["train"]}"#);
    let mut watch = fleet
        .cli(&["status", "train", "--watch", "--timeout", "60"])
        .spawn_guarded();
    fleet.wait_for("train.sessions");
    watch.kill().unwrap();
    watch.wait().unwrap();
    wait_for_release(&fleet);
}

fn wait_for_release(fleet: &Fleet) {
    let active = std::fs::File::options()
        .write(true)
        .open(fleet.0.path().join("train.active"))
        .unwrap();
    let start = std::time::Instant::now();
    while active.try_lock().is_err() {
        assert!(
            start.elapsed().as_secs() < 3,
            "hidden collector still alive"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[test]
fn delayed_start_cannot_recreate_a_released_fixture() {
    let fleet = Fleet::new();
    let path = fleet.0.path().to_owned();
    let mut launch = fleet.cli(&["--fleetop-resident", "1"]);
    launch.current_dir(path.parent().unwrap());
    drop(fleet);
    assert!(!launch.status().unwrap().success());
    assert!(!path.exists());
}

#[test]
fn hidden_leases_share_one_retry_budget_until_manual_reconnect() {
    let fleet = Fleet::new();
    fleet.configure("Host offline", r#"{"hidden":["offline"]}"#);
    fleet
        .cli(&["daemon", "start"])
        .env("FLEETOP_TEST_RETRY_MS", "100")
        .output()
        .unwrap();
    for attempt in 1..=3 {
        if attempt > 1 {
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
        let row = fleet.json(&["status", "offline"], 1);
        assert_eq!(row["data"]["servers"][0]["retries_exhausted"], attempt == 3);
    }
    fleet.json(&["status", "offline", "--fresh"], 1);
    fleet.json(&["unhide", "offline"], 0);
    fleet.json(&["status", "offline"], 1);
    assert_eq!(fleet.sessions("offline"), 3);
    fleet.json(&["reconnect", "offline"], 1);
    assert_eq!(fleet.sessions("offline"), 4);
}

#[test]
fn hidden_retry_budget_follows_the_destination_across_leases() {
    use std::fs;

    let fleet = Fleet::new();
    fleet.configure("Include *.conf", r#"{"hidden":["train"]}"#);
    let config = fleet.0.path().join(".ssh/train.conf");
    fs::write(&config, "Host train\nhostname old").unwrap();
    fleet.frame("train", "failure:Connection refused");
    fleet
        .cli(&["daemon", "start"])
        .env("FLEETOP_TEST_RETRY_MS", "0")
        .output()
        .unwrap();
    let mut client = fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
        .unwrap()
        .unwrap();
    let train = ["train".into()];
    assert!(client.status(&train).unwrap().servers[0].retries_exhausted);
    assert_eq!(client.info().unwrap().monitored, 0);

    fleet.sample("train", 2048);
    fs::write(&config, "Host train\nhostname old\n# unchanged").unwrap();
    assert!(client.status(&train).unwrap().servers[0].retries_exhausted);
    assert_eq!(client.info().unwrap().monitored, 0);
    assert_eq!(fleet.sessions("train"), 3);

    fs::write(fleet.0.path().join("train.slow"), "").unwrap();
    fs::write(&config, "Host train\nhostname new").unwrap();
    fleet.json(&["hosts", "train"], 0);
    fleet.json(&["unhide", "train"], 0);
    let rows = client.reconnect_and_wait(train.to_vec()).unwrap();
    assert!(rows[0].outcome == fleetop_core::daemon::Outcome::Connecting);
    assert_eq!(client.status(&train).unwrap().summary.online, 1);
    assert_eq!(fleet.sessions("train"), 4);
    assert!(!fleet.0.path().join("train.overlap").exists());
}

#[test]
fn simultaneous_queries_spend_one_pending_transient_retry_only() {
    let fleet = Fleet::new();
    fleet.configure("Host offline auth key", "{}");
    fleet.frame("auth", "failure:Permission denied (publickey).");
    fleet.frame("key", "failure:Host key verification failed.");
    let initial = fleet.json(&["status"], 1);
    assert!(!initial.to_string().contains("secret"));
    assert!(
        (29..=30).contains(
            &initial["data"]["servers"][0]["retry_in_seconds"]
                .as_u64()
                .unwrap()
        )
    );
    let devices = fleet.json(&["devices", "--fresh"], 1);
    assert!(devices["data"]["servers"][0]["retry_in_seconds"].is_number());
    assert_eq!(fleet.sessions("offline"), 1);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    std::thread::scope(|s| {
        for _ in 0..5 {
            s.spawn(|| fleet.json(&["status"], 1));
        }
    });
    assert_eq!(fleet.sessions("offline"), 2);
    assert_eq!(fleet.sessions("auth"), 1);
    assert_eq!(fleet.sessions("key"), 1);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let exhausted = fleet.json(&["status", "offline"], 1);
    assert_eq!(exhausted["data"]["servers"][0]["retries_exhausted"], true);
    fleet.json(&["status", "offline", "--fresh"], 1);
    assert_eq!(fleet.sessions("offline"), 3);
    fleet.json(&["reconnect", "offline"], 1);
    let resumed = fleet.json(&["status", "offline"], 1);
    assert_eq!(resumed["data"]["servers"][0]["retries_exhausted"], false);
    assert_eq!(fleet.sessions("offline"), 4);
    assert_eq!(fleet.sessions("auth"), 1);
}

#[test]
fn reconnect_reports_each_attempt_and_leaves_healthy_sessions_alone() {
    let fleet = Fleet::new();
    fleet.configure("Host train eval offline", "{}");
    fleet.sample("train", 1024);
    fleet.frame("eval", "disconnect");
    fleet.json(&["status"], 3);
    fleet.sample("eval", 2048);
    let result = fleet.json(&["reconnect", "train", "eval", "offline"], 3);
    assert_eq!(result["data"]["servers"][0]["outcome"], "already_online");
    assert_eq!(result["data"]["servers"][1]["outcome"], "recovered");
    assert_eq!(result["errors"][0]["alias"], "offline");
    fleet.json(&["reconnect"], 1);
    assert_eq!(fleet.sessions("train"), 1);
    assert_eq!(fleet.sessions("eval"), 2);
    assert_eq!(fleet.sessions("offline"), 3);
}

#[test]
fn overlapping_fresh_queries_share_the_next_frame_and_disconnect_invalidates_it() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.sample("train", 1024);
    fleet.json(&["status"], 0);
    std::thread::scope(|scope| {
        let fresh = || fleet.json(&["status", "--fresh", "--timeout", "5"], 0);
        let a = scope.spawn(fresh);
        let b = scope.spawn(fresh);
        let start = std::time::Instant::now();
        while fleet.json(&["daemon", "status"], 0)["data"]["clients"] != 3 {
            assert!(start.elapsed().as_secs() < 4);
        }
        fleet.sample("train", 2048);
        for result in [a.join().unwrap(), b.join().unwrap()] {
            assert_eq!(result["data"]["servers"][0]["memory"]["total_mib"], 2048);
        }
    });
    fleet.frame("train", "disconnect");
    let result = fleet.json(&["status", "--fresh", "--timeout", "1"], 1);
    let row = &result["data"]["servers"][0];
    assert_eq!(row["state"], "unreachable");
    assert_eq!(row["stale"], true);
    assert!(row["last_sample_at"].is_string());
    assert_eq!(result["data"]["summary"]["vendors"], serde_json::json!({}));
    let text = fleet.cli(&["status"]).output().unwrap();
    assert_eq!(text.status.code(), Some(1));
    let reason = String::from_utf8(text.stderr).unwrap();
    assert!(reason.contains("train:") && reason.contains("stale"));
    assert_eq!(fleet.sessions("train"), 1);
}

#[test]
fn dashboard_reopens_on_the_same_live_readings_and_trends() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.sample("train", 1024);
    let status = fleet.json(&["status"], 0);
    let connect = || {
        fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
            .unwrap()
            .unwrap()
    };
    {
        let mut client = connect();
        let frame = client.dashboard().next_frame().unwrap();
        let host = &frame.hosts[0];
        assert_eq!(
            status["data"]["servers"][0]["memory"]["total_mib"],
            host.ram.total_mib.unwrap()
        );
        assert_eq!(host.processes.as_ref().unwrap()[0].pid, 1);
        assert_eq!(host.gpus_used_by_login(), 1);
    }
    fleet.sample("train", 2048);
    fleet.wait_for("train-2048");
    let mut client = connect();
    let mut feed = client.dashboard();
    let mut frame = feed.next_frame().unwrap();
    if frame.hosts[0].ram.total_mib != Some(2048) {
        frame = feed.next_frame().unwrap();
    }
    assert_eq!(frame.hosts[0].ram.total_mib, Some(2048));
    assert_eq!(frame.hosts[0].gpus[0].memory_history.len(), 2);
    assert_eq!(fleet.sessions("train"), 1);
}

#[test]
fn timeout_keeps_successful_peers_and_reports_missing_evidence() {
    let fleet = Fleet::new();
    fleet.configure("Host train slow", "{}");
    fleet.sample("train", 1024);
    fleet.json(&["status", "train"], 0);
    let result = fleet.json(&["status", "--timeout", "0.1"], 3);
    assert_eq!(result["data"]["summary"]["online"], 1);
    assert_eq!(result["data"]["summary"]["vendors"]["nvidia"]["free"], 1);
    assert_eq!(result["errors"][0]["alias"], "slow");
    let slow = result["data"]["servers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["alias"] == "slow")
        .unwrap();
    assert_eq!(slow["state"], "never_sampled");
    assert!(slow["last_sample_at"].is_null());
    assert_eq!(result["errors"][0]["code"], "timeout");
    let result = fleet.json(
        &[
            "status",
            "train",
            "--fresh",
            "--by-user",
            "--timeout",
            "0.1",
        ],
        1,
    );
    assert_eq!(result["data"]["users"], serde_json::json!({}));
    let row = &result["data"]["servers"][0];
    assert_eq!(row["state"], "online");
    assert!(row["last_sample_at"].as_str().unwrap().ends_with('Z'));
    assert_eq!(row["devices"], serde_json::json!([]));
    assert_eq!(result["data"]["summary"]["online"], 0);
    assert_eq!(result["errors"][0]["code"], "timeout");
    let bad = fleet.json(&["status", "--timeout", "0", "--wrong"], 2);
    assert_eq!(bad["errors"].as_array().unwrap().len(), 2);
}

#[test]
fn shared_edits_wake_the_dashboard_and_survive_stale_preferences() {
    let fleet = Fleet::new();
    fleet.configure("Host train eval", r#"{"hidden":["eval"],"theme":"dark"}"#);
    fleet.sample("train", 1024);
    fleet.sample("eval", 2048);
    fleet.json(&["status"], 0);
    let connect = || {
        fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
            .unwrap()
            .unwrap()
    };
    let mut viewer = connect();
    let mut feed = viewer.dashboard();
    let initial = feed.next_frame().unwrap();
    let mut editor = connect();
    let mut settings = initial.settings.clone();
    settings.organization.rename("train", "Training");
    settings.organization.hidden.remove("eval");
    editor.commit(initial.settings_revision, settings).unwrap();
    let changed = feed.next_frame().unwrap();
    assert_eq!(
        changed.settings.organization.display_name("train"),
        "Training"
    );
    assert_eq!(changed.hosts.len(), 2);
    assert!(
        editor
            .commit(initial.settings_revision, initial.settings)
            .is_err()
    );
    editor
        .save_preferences(&serde_json::json!({"theme":"light","names":{},"hidden":["train"]}))
        .unwrap();
    let saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fleet.0.path().join("Fleetop/layout.json")).unwrap())
            .unwrap();
    assert_eq!(saved["theme"], "light");
    assert_eq!(saved["names"]["train"], "Training");
    assert_eq!(saved["hidden"], serde_json::json!([]));
    fleet.wait_for("eval-2048");
    assert_eq!(fleet.sessions("train"), 1);
    assert_eq!(fleet.sessions("eval"), 1);
}

#[test]
fn rule_changes_require_two_new_samples() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.json(&["daemon", "start"], 0);
    let mut client = fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
        .unwrap()
        .unwrap();
    client.set_alert("train", true).unwrap();
    fleet.frame("train", "@fleetop:gpu\n0,H100,0,0,81920\n1,H100,0,80,81920\n@fleetop:gpu-status 0\n@fleetop:process\ngpu 0\ngpu 1\njob 1 42 80\nps 42 lee 1 120\nargs 42 1 586f7267003a3000\n@fleetop:end");
    client.status(&[]).unwrap();
    let mut initial = client.dashboard().next_frame().unwrap();
    let job = &initial.hosts[0].processes.as_ref().unwrap()[0];
    let rule = fleetop_core::model::IgnoreRule::from_process(job).unwrap();
    initial.settings.ignored.insert("train".into(), vec![rule]);
    client
        .commit(initial.settings_revision, initial.settings)
        .unwrap();
    let mut feed = client.dashboard();
    assert_eq!(feed.next_frame().unwrap().hosts[0].free_gpus(), 2);
    fleet.sample("train", 1024);
    assert!(feed.next_frame().unwrap().alerts[0].triggered.is_none());
    fleet.sample("train", 2048);
    assert!(feed.next_frame().unwrap().alerts[0].triggered.is_some());
}

#[test]
fn dashboard_rules_reclassify_cached_jobs_without_losing_diagnostics() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.frame("train", "@fleetop:gpu\n0,H100,0,80,81920\n@fleetop:gpu-status 0\n@fleetop:process\ngpu 0\njob 0 42 80\nps 42 lee 1 120\nargs 42 1 586f7267003a3000\n@fleetop:conditions\nquery-failed\n@fleetop:end");
    fleet.json(&["status"], 0);
    let mut client = fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
        .unwrap()
        .unwrap();
    let mut initial = client.dashboard().next_frame().unwrap();
    let host = &initial.hosts[0];
    assert!(!host.diagnostics.is_empty());
    let job = &host.processes.as_ref().unwrap()[0];
    assert_eq!(job.command_text(), Some("Xorg :0"));
    let rule = fleetop_core::model::IgnoreRule::from_process(job).unwrap();
    initial.settings.ignored.insert("train".into(), vec![rule]);
    client
        .commit(initial.settings_revision, initial.settings)
        .unwrap();
    let mut frame = client.dashboard().next_frame().unwrap();
    assert_eq!(frame.hosts[0].free_gpus(), 1);
    assert_eq!(frame.hosts[0].ignored_processes.len(), 1);
    assert_eq!(frame.hosts[0].last_seen, host.last_seen);
    assert_eq!(frame.hosts[0].gpus[0].memory.used_mib, Some(80));
    assert_eq!(
        fleet.json(&["status"], 0)["data"]["summary"]["vendors"]["nvidia"]["free"],
        1
    );
    std::fs::write(fleet.0.path().join("Fleetop/layout.json"), "broken").unwrap();
    frame.settings.ignored.clear();
    assert!(
        client
            .commit(frame.settings_revision, frame.settings)
            .is_err()
    );
    assert_eq!(
        client.dashboard().next_frame().unwrap().hosts[0].free_gpus(),
        1
    );
    assert_eq!(fleet.sessions("train"), 1);
}

#[test]
fn status_reports_only_failures_that_affect_the_overview() {
    let fleet = Fleet::new();
    fleet.configure("Host healthy mixed", "{}");
    fleet.frame("healthy", "@fleetop:gpu\n0,H100,0,0,81920\n@fleetop:gpu-status 0\n@fleetop:process\ngpu 0\n@fleetop:conditions\nquery-failed\n@fleetop:end");
    fleet.frame("mixed", "@fleetop:gpu\n0,H100,0,0,81920\n@fleetop:gpu-status 0\n@fleetop:process\ngpu 0\n@fleetop:source amd\n@fleetop:gpu-status 1\n@fleetop:end");
    let result = fleet.json(&["status"], 3);
    assert_eq!(result["data"]["summary"]["vendors"]["nvidia"]["free"], 2);
    assert_eq!(result["errors"].as_array().unwrap().len(), 1);
    assert_eq!(result["errors"][0]["alias"], "mixed");
    assert_eq!(result["errors"][0]["vendor"], "amd");
    let text = fleet
        .cli(&["status", "healthy", "--wide"])
        .output()
        .unwrap();
    assert!(text.status.success());
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(text.contains("H100") && text.contains("1 free") && text.contains("Online"));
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
fn simultaneous_queries_share_collectors_even_after_every_client_exits() {
    let fleet = Fleet::new();
    fleet.configure("Host train eval hidden", r#"{"hidden":["hidden"]}"#);
    fleet.sample("train", 1024);
    fleet.sample("eval", 2048);
    let runs = std::thread::scope(|s| {
        let clients: Vec<_> = (0..4)
            .map(|_| s.spawn(|| fleet.json(&["status", "train"], 0)))
            .collect();
        clients
            .into_iter()
            .map(|c| c.join().unwrap())
            .collect::<Vec<_>>()
    });
    for result in runs {
        assert_eq!(result["data"]["servers"].as_array().unwrap().len(), 1);
        let row = &result["data"]["servers"][0];
        assert_eq!(row["alias"], "train");
        assert_eq!(row["memory"]["total_mib"], 1024);
        assert_eq!(row["devices"][0]["model"], "H100");
        assert_eq!(row["state"], "online");
    }
    fleet.wait_for("eval-2048");
    fleet.sample("train", 4096);
    fleet.wait_for("train-4096");
    let all = fleet.json(&["status"], 0);
    let data = &all["data"];
    assert_eq!(data["servers"][0]["memory"]["total_mib"], 4096);
    assert_eq!(data["servers"][0]["cpu_percent"], 50);
    assert_eq!(data["summary"]["online"], 2);
    assert_eq!(data["summary"]["unreachable"], 0);
    assert_eq!(
        data["summary"]["vendors"]["nvidia"],
        serde_json::json!({"total":4,"free":2,"mine":2})
    );
    let info = fleet.json(&["daemon", "status"], 0);
    assert_eq!(info["data"]["monitored"], 2);
    assert_eq!(info["data"]["connected"], 2);
    assert_eq!(fleet.sessions("train"), 1);
    assert_eq!(fleet.sessions("eval"), 1);
    assert_eq!(fleet.sessions("hidden"), 0);
}

#[test]
fn running_clients_share_committed_settings_and_keep_partial_results() {
    let fleet = Fleet::new();
    fleet.configure("Host train offline hidden", r#"{"hidden":["hidden"]}"#);
    fleet.sample("train", 1024);
    let partial = fleet.json(&["status", "train", "offline"], 3);
    assert_eq!(partial["status"], "partial");
    assert_eq!(partial["errors"][0]["alias"], "offline");
    assert_eq!(partial["data"]["summary"]["online"], 1);
    assert_eq!(partial["data"]["summary"]["unreachable"], 1);
    let mut client = fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
        .unwrap()
        .unwrap();
    let mut subscription = client.subscribe(vec!["train".into()]);
    assert_eq!(
        subscription.next_status().unwrap().servers[0]
            .memory
            .total_mib,
        Some(1024)
    );
    fleet.sample("train", 3072);
    assert_eq!(
        subscription.next_status().unwrap().servers[0]
            .memory
            .total_mib,
        Some(3072)
    );
    let info = fleet.json(&["daemon", "status"], 0);
    assert_eq!(info["data"]["clients"], 2);
    assert_eq!(info["data"]["reconnecting"], 1);
    std::fs::write(
        fleet.0.path().join("Fleetop/layout.json"),
        r#"{"hidden":["train"]}"#,
    )
    .unwrap();
    assert_eq!(
        fleet.json(&["status", "train"], 0)["data"]["servers"][0]["memory"]["total_mib"],
        3072
    );
    assert_eq!(
        fleet.json(&["hide", "train"], 1)["errors"][0]["code"],
        "settings_write"
    );
    assert_eq!(
        fleet.json(&["hosts", "train"], 0)["data"][0]["hidden"],
        false
    );
    assert_eq!(fleet.json(&["hosts"], 0)["data"][2]["hidden"], true);
    assert_eq!(fleet.sessions("train"), 1);
    assert_eq!(fleet.sessions("hidden"), 0);
}

#[test]
fn empty_status_succeeds_unless_a_match_is_required() {
    let fleet = Fleet::new();
    let result = fleet.json(&["status", "--fresh"], 0);
    assert_eq!(result["data"]["servers"], serde_json::json!([]));
    assert_eq!(
        fleet.json(&["status", "--require-match"], 5)["status"],
        "success"
    );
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
