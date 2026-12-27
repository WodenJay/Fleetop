use crate::support::Fleet;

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

fn live_sample(
    fleet: &Fleet,
    feed: &mut fleetop_core::daemon::DashboardFeed<'_>,
    mib: u64,
) -> fleetop_core::daemon::Dashboard {
    fleet.sample("train", mib);
    let start = std::time::Instant::now();
    loop {
        let frame = feed.next_frame().unwrap();
        if frame.hosts[0].ram.total_mib == Some(mib) {
            return frame;
        }
        assert!(start.elapsed().as_secs() < 5, "missing train sample {mib}");
    }
}

#[test]
fn gpu_monitoring_pauses_alerts_and_requires_two_new_live_samples() {
    use fleetop_core::daemon::Monitoring;
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.json(&["alert", "add", "train"], 0);
    let mut client = fleet.client();
    let mut feed = client.dashboard();
    let mut sample = |mib| live_sample(&fleet, &mut feed, mib);
    assert!(sample(1000).alerts[0].armed("train"));
    fleet.set_monitoring(Monitoring::CpuOnly);
    let paused = sample(1001);
    assert!(paused.alerts[0].armed("train"));
    assert!(paused.hosts[0].gpus.is_empty());
    let error = fleet.client().set_alert("train", true).err().unwrap();
    assert!(error.to_string().contains("GPU Monitoring"));
    std::fs::remove_file(fleet.0.path().join("train.sample")).unwrap();
    fleet.set_monitoring(Monitoring::GpuOnly);
    let resumed = sample(1002);
    assert!(resumed.alerts[0].armed("train"));
    assert_eq!(
        resumed.hosts[0].processes.as_ref().unwrap()[0].cpu_percent,
        None
    );
    assert!(sample(1003).alerts[0].triggered.is_some());
    assert_eq!(fleet.sessions("train"), 3);
}

#[test]
fn changing_only_cpu_preserves_live_gpu_confirmation() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.json(&["alert", "add", "train"], 0);
    fleet.sample("train", 1000);
    let mut client = fleet.client();
    client.status(&[]).unwrap();
    std::fs::remove_file(fleet.0.path().join("train.sample")).unwrap();
    fleet.set_monitoring(fleetop_core::daemon::Monitoring::GpuOnly);
    fleet.sample("train", 1001);
    let mut feed = client.dashboard();
    let start = std::time::Instant::now();
    loop {
        let frame = feed.next_frame().unwrap();
        if frame.hosts[0].ram.total_mib == Some(1001) {
            assert!(frame.alerts[0].triggered.is_some());
            break;
        }
        assert!(start.elapsed().as_secs() < 5);
    }
}

#[test]
fn paused_alerts_do_not_keep_lazy_streams_awake() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.json(&["alert", "add", "train"], 0);
    fleet.set_monitoring(fleetop_core::daemon::Monitoring::CpuOnly);
    fleet.wait_for("train.stream-paused");
    fleet.sample("train", 1024);
    fleet.wait_deferred("train-1024");
    let alerts = fleet.cli(&["alert", "list"]).output().unwrap();
    assert!(String::from_utf8(alerts.stdout).unwrap().contains("Paused"));
    assert_eq!(
        fleet.json(&["alert", "list"], 0)["data"]["alerts"][0]["state"],
        "paused"
    );
    let add = fleet.json(&["alert", "add"], 1);
    assert_eq!(add["errors"][0]["code"], "monitoring_disabled");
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
    let mut client = fleet.client();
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
    fleet.client().shutdown().unwrap();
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
    let mut desktop = fleet.client();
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
    let mut desktop = fleet.client();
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
    fleet.json(&["daemon", "start"], 0);
    fleet.wait_for("train.stream-paused");
    let amd = fleet.json(&["alert", "add", "train", "--vendor", "amd"], 0);
    let mut desktop = fleet.client();
    desktop.set_alert("train", true).unwrap();
    // A sample collected before the wake acknowledgement is cached, not live evidence.
    assert!(desktop.sync_stats().unwrap().is_empty());
    let mut feed = desktop.dashboard();
    assert_eq!(feed.next_frame().unwrap().alerts.len(), 2);
    let first = live_sample(&fleet, &mut feed, 1024);
    assert!(first.alerts.iter().all(|a| a.triggered.is_none()));
    let alerts = live_sample(&fleet, &mut feed, 2048).alerts;
    assert_eq!(alerts[0].id, amd["data"]["id"]);
    assert!(alerts[0].triggered.is_none());
    assert!(alerts[1].triggered.is_some());
}

#[test]
fn joint_alert_requires_consecutive_evidence_on_one_server_and_delivers_once() {
    let fleet = Fleet::new();
    fleet.configure("Host train eval", r#"{"alert_sound":"glass"}"#);
    let added = fleet.json(&["alert", "add", "train", "eval"], 0);
    {
        let mut desktop = fleet.client();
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
    let mut reopened = fleet.client();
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
fn background_streams_only_armed_targets_and_skips_cached_evidence() {
    let fleet = Fleet::new();
    fleet.configure("Host train other", "{}");
    fleet.sample("train", 1000);
    fleet.sample("other", 1000);
    fleet.json(&["status"], 0);
    fleet.wait_for("train.stream-paused");
    fleet.sample("train", 1001);
    fleet.wait_for("train-1001");
    fleet.json(&["alert", "add", "train"], 0);
    fleet.wait_for("train-1001.sent");
    fleet.wait_for("other.stream-paused");
    fleet.sample("other", 1002);
    fleet.wait_deferred("other-1002");
    fleet.sample("train", 1002);
    fleet.wait_for("train-1002.sent");
    {
        let mut client = fleet.client();
        let mut feed = client.dashboard();
        let mut frame = feed.next_frame().unwrap();
        if frame.hosts[0].ram.total_mib != Some(1002) {
            frame = feed.next_frame().unwrap();
        }
        assert_eq!(frame.hosts[0].ram.total_mib, Some(1002));
        assert!(frame.alerts[0].triggered.is_none());
    }
    fleet.sample("train", 1003);
    fleet.wait_for("notifications");
    fleet.wait_for("train.stream-paused");
    assert_eq!(fleet.sessions("train"), 1);
}

#[test]
fn alert_survives_restart_and_fires_once_without_clients() {
    let fleet = Fleet::new();
    fleet.configure("Host train", r#"{"alert_sound":"glass"}"#);
    let added = fleet.json(&["alert", "add", "train"], 0);
    assert_eq!(added["data"]["state"], "waiting");
    assert_eq!(
        fleet.json(&["alert", "add", "train"], 0)["data"],
        added["data"]
    );
    fleet.sample("train", 1024);
    let first = fleet.client().status(&[]).unwrap();
    assert_eq!(
        first.servers[0].last_sample_at,
        fleet.client().status(&[]).unwrap().servers[0].last_sample_at
    );
    {
        let mut watcher = fleet.client();
        let mut query = fleetop_core::daemon::StatusOptions::default();
        query.filter.search = Some("no-match".into());
        let mut filtered = watcher.subscribe(vec![]).with_options(query);
        assert!(filtered.next_status().unwrap().servers.is_empty());
        assert!(filtered.refresh().unwrap().servers.is_empty());
    }
    let pending = fleet
        .client()
        .dashboard()
        .next_frame()
        .unwrap()
        .alerts
        .remove(0);
    assert_eq!(added["data"]["id"], pending.id);
    assert!(pending.triggered.is_none());
    fleet.client().shutdown().unwrap();
    fleet.json(&["status"], 0);
    let mut client = fleet.client();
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
    let alerts = fleet.client().dashboard().next_frame().unwrap().alerts;
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].id, pending.id);
    let trigger = alerts[0].triggered.as_ref().unwrap();
    assert_eq!(trigger.alias, "train");
    assert!(!trigger.at.is_empty());
    assert_eq!(trigger.devices.len(), 1);
    assert_eq!(trigger.devices[0].vendor, fleetop_core::model::Vendor::Amd);
    assert_eq!(trigger.devices[0].id, "7");
    fleet.client().shutdown().unwrap();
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
    assert_eq!(
        fleet.client().dashboard().next_frame().unwrap().alerts,
        alerts
    );
    assert_eq!(
        std::fs::read_to_string(fleet.0.path().join("notifications"))
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["train Glass"]
    );
    fleet.client().shutdown().unwrap();
    fleet.json(&["alert", "remove", &pending.id], 0);
    assert_eq!(
        fleet.json(&["daemon", "status"], 0)["data"]["running"],
        false
    );
    fleet.json(&["daemon", "start"], 0);
    assert!(
        fleet
            .client()
            .dashboard()
            .next_frame()
            .unwrap()
            .alerts
            .is_empty()
    );
}
