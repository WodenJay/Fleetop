mod support;
use fleetop_core::daemon::Client;
use serde_json::json;
use support::Fleet;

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
    fleet.json(&["hide", "spare"], 0);
    assert!(pinned.refresh().unwrap().servers.is_empty());
    fleet.json(&["pin", "train"], 0);
    fleet.json(&["daemon", "restart"], 0);
    let recovered = pinned.next_status().unwrap();
    assert_eq!(recovered.servers.len(), 1);
    assert_eq!(recovered.servers[0].alias, "train");
}
