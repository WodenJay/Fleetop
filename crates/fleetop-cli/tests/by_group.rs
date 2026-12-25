mod support;
use fleetop_core::daemon::Client;
use serde_json::json;
use support::Fleet;

#[test]
fn empty_groups_persist_without_monitoring() {
    let fleet = Fleet::new();
    fleet.configure("Host train hidden", r#"{"hidden":["hidden"]}"#);
    fleet.json(&["group", "create", "Lab"], 0);
    for name in [" ", "Pinned", "unreachable", "Hosts", "lab", "bad\nname"] {
        fleet.json(&["group", "create", name], 2);
    }
    assert_eq!(
        fleet.json(&["group", "list"], 0)["data"],
        json!([
            {"name":"Hosts","aliases":["train","hidden"]}, {"name":"Lab","aliases":[]}
        ])
    );
    assert!(Client::connect_isolated(fleet.0.path()).unwrap().is_none());
}

#[test]
fn moves_validate_every_target_before_changing_original_groups() {
    let fleet = Fleet::new();
    fleet.configure(
        "Host train hidden",
        r#"{"hidden":["hidden"],"pins":["hidden","train"]}"#,
    );
    fleet.json(&["group", "create", "Lab"], 0);
    for (dest, count) in [("Pinned", 3), ("Missing", 3), ("Lab", 2)] {
        let bad = fleet.json(&["group", "move", dest, "train", "missing1", "missing2"], 2);
        assert_eq!(bad["errors"].as_array().unwrap().len(), count);
        assert_eq!(
            fleet.json(&["hosts", "train"], 0)["data"][0]["group"],
            "Hosts"
        );
    }
    fleet.json(&["group", "move", "Lab", "train", "hidden"], 0);
    let members = fleet.json(&["hosts", "--group", "Lab", "--pinned"], 0);
    assert_eq!(members["data"].as_array().unwrap().len(), 2);
    fleet.json(&["group", "move", "Hosts", "train"], 0);
    assert_eq!(
        fleet.json(&["hosts", "train"], 0)["data"][0]["group"],
        "Hosts"
    );
    assert!(Client::connect_isolated(fleet.0.path()).unwrap().is_none());
}

#[test]
fn group_edits_follow_live_targets_without_reconnecting() {
    let fleet = Fleet::new();
    fleet.configure(
        "Host train offline hidden",
        &json!({
            "groups":[{"name":"Lab","aliases":["hidden","offline","train"]}],
            "hidden":["hidden"], "pins":["offline","hidden"], "collapsed":["Lab"],
            "names":{"offline":"Archive"}, "notes":{"hidden":{"text":"keep", "updated":123}},
            "ignored":{"train":[{"user":"lee","program":"python","command_hash":vec![0;32]}]}
        })
        .to_string(),
    );
    for protected in ["Hosts", "Pinned", "Unreachable"] {
        fleet.json(&["group", "remove", protected], 2);
        let invalid = fleet.json(&["group", "rename", protected, "Lab"], 2);
        assert_eq!(invalid["errors"].as_array().unwrap().len(), 2);
    }
    fleet.sample("train", 1024);
    fleet.json(&["status"], 3);
    let connect = || Client::connect_isolated(fleet.0.path()).unwrap().unwrap();
    let mut client = connect();
    let mut dashboard = client.dashboard();
    dashboard.next_frame().unwrap();
    let mut watcher = connect();
    let mut query = fleetop_core::daemon::StatusOptions::default();
    query.scope.groups.push("Lab".into());
    let mut subscription = watcher.subscribe(vec![]).with_options(query);
    assert_eq!(subscription.refresh().unwrap().servers.len(), 2);
    fleet.json(&["group", "rename", "Lab", "Team"], 0);
    let renamed = dashboard.next_frame().unwrap().settings.organization;
    assert_eq!(renamed.original_group("offline"), "Team");
    assert_eq!(
        serde_json::to_value(renamed).unwrap()["collapsed"],
        json!(["Team"])
    );
    assert_eq!(
        subscription.refresh().unwrap().groups["Team"].unreachable,
        1
    );
    fleet.json(&["group", "remove", "Team"], 0);
    let saved = dashboard.next_frame().unwrap().settings;
    let org = saved.organization;
    assert_eq!(org.original_group("hidden"), "Hosts");
    assert!(org.hidden.contains("hidden") && org.pinned("hidden") && org.pinned("offline"));
    assert_eq!(org.note("hidden").unwrap().text, "keep");
    assert_eq!(org.display_name("offline"), "Archive");
    assert_eq!(saved.ignored["train"][0].program, "python");
    assert_eq!(fleet.sessions("train"), 1);
    assert_eq!(fleet.sessions("hidden"), 0);
    fleet.json(&["group", "create", "Lab"], 0);
    fleet.json(&["group", "move", "Lab", "train"], 0);
    assert!(subscription.refresh().unwrap().servers.is_empty());
}

#[test]
fn group_summaries_match_dashboard_counts_in_text_and_json() {
    let fleet = Fleet::new();
    fleet.configure(
        "Host train offline spare",
        r#"{"groups":[{"name":"Lab","aliases":["offline","train"]}],"pins":["offline","train"]}"#,
    );
    fleet.sample("train", 1024);
    fleet.sample("spare", 2048);
    let args = [
        "status",
        "--group",
        "Lab",
        "--group",
        "Hosts",
        "--group",
        "Lab",
        "--by-group",
        "--by-user",
    ];
    let data = &fleet.json(&args, 3)["data"];
    let lab =
        json!({"online":1,"unreachable":1,"vendors":{"nvidia":{"total":2,"free":1,"mine":1}}});
    assert_eq!(data["groups"]["Lab"], lab);
    assert_eq!(data["groups"]["Hosts"]["online"], 1);
    assert_eq!(data["summary"]["online"], 2);
    assert_eq!(data["users"]["lee"]["servers"], 2);
    let frame = Client::connect_isolated(fleet.0.path())
        .unwrap()
        .unwrap()
        .dashboard()
        .next_frame()
        .unwrap();
    let counts = fleetop_core::summary::totals(
        frame
            .hosts
            .iter()
            .filter(|h| frame.settings.organization.original_group(&h.alias) == "Lab"),
    );
    assert_eq!(serde_json::to_value(counts).unwrap(), lab);
    let text = String::from_utf8(fleet.cli(&args).output().unwrap().stdout).unwrap();
    assert!(
        text.contains("Lab: 1 online, 1 unreachable\nNVIDIA: 2 total, 1 free, 1 mine"),
        "{text}"
    );
    assert!(text.contains("Hosts: 1 online, 0 unreachable"));
}

#[test]
fn original_groups_intersect_pins_and_follow_dashboard_edits() {
    let fleet = Fleet::new();
    fleet.configure("Host train offline spare hidden", r#"{"groups":[{"name":"Lab","aliases":["offline","train","hidden"]}],"hidden":["hidden"],"collapsed":["Lab"]}"#);
    let bad = fleet.json(
        &["status", "train", "--group", "Lab", "--group", "missing"],
        2,
    );
    assert_eq!(bad["errors"].as_array().unwrap().len(), 2);
    fleet.sample("train", 2048);
    fleet.sample("spare", 1024);
    fleet.json(&["rename", "offline", "Archive"], 0);
    fleet.json(&["pin", "offline", "hidden", "spare"], 0);
    let result = fleet.json(
        &["status", "--group", "Lab", "--group", "Lab", "--pinned"],
        1,
    );
    let rows = result["data"]["servers"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["alias"], "offline");
    assert_eq!(rows[0]["state"], "unreachable");
    let mut client = Client::connect_isolated(fleet.0.path()).unwrap().unwrap();
    let mut dashboard = client.dashboard();
    let frame = dashboard.next_frame().unwrap();
    assert_eq!(
        frame.settings.organization.display_name("offline"),
        "Archive"
    );
    assert!(frame.settings.organization.pinned("offline"));
    fleet.json(&["unpin", "offline"], 0);
    let mut frame = dashboard.next_frame().unwrap();
    assert!(!frame.settings.organization.pinned("offline"));
    assert_eq!(
        fleet.json(
            &["status", "--group", "Lab", "--pinned", "--require-match"],
            5
        )["data"]["servers"],
        json!([])
    );
    assert_eq!(fleet.sessions("hidden"), 0);
    fleet.wait_for("train-2048");
    fleet.wait_for("spare-1024");
    fleet.frame("train", "2049");
    let mut watcher = Client::connect_isolated(fleet.0.path()).unwrap().unwrap();
    let mut query = fleetop_core::daemon::StatusOptions::default();
    query.scope.groups.push("Lab".into());
    let mut subscription = watcher.subscribe(vec![]).with_options(query);
    assert_eq!(subscription.next_status().unwrap().servers.len(), 2);
    frame.settings.organization.place("spare", "Lab", None);
    client
        .commit(frame.settings_revision, frame.settings)
        .unwrap();
    assert_eq!(subscription.refresh().unwrap().servers.len(), 3);
    drop(subscription);
    fleet.json(&["pin", "spare"], 0);
    let mut query = fleetop_core::daemon::StatusOptions::default();
    query.scope.groups.push("Lab".into());
    query.scope.pinned = true;
    query.filter.search = Some("H100".into());
    let mut pinned = watcher.subscribe(vec![]).with_options(query);
    assert_eq!(pinned.next_status().unwrap().servers[0].alias, "spare");
    fleet.json(&["group", "rename", "Lab", "Team"], 0);
    let renamed = pinned.refresh().unwrap();
    assert_eq!(renamed.servers.len(), 1);
    assert_eq!(renamed.groups["Team"].online, 1);
    fleet.json(&["hide", "spare"], 0);
    assert!(pinned.refresh().unwrap().servers.is_empty());
    fleet.json(&["pin", "train"], 0);
    fleet.json(&["daemon", "restart"], 0);
    let recovered = pinned.next_status().unwrap();
    assert_eq!(recovered.groups["Team"].online, 1);
    assert_eq!(recovered.servers.len(), 1);
    assert_eq!(recovered.servers[0].alias, "train");
}
