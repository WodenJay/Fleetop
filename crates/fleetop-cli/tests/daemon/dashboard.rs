use crate::support::Fleet;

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
    let mut client = fleet.client();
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
    fleet.json(&["daemon", "start"], 0);
    let mut client = fleet.client();
    client.set_alert("train", true).unwrap();
    let layout = serde_json::json!({"alerts":[],"theme":"dark"});
    let revision = client.dashboard().next_frame().unwrap().settings_revision;
    client.commit_layout(revision, &layout).unwrap();
    client.save_preferences(&layout).unwrap();
    assert!(client.dashboard().next_frame().unwrap().alerts[0].armed("train"));
    client.set_alert("train", false).unwrap();
    assert!(client.dashboard().next_frame().unwrap().alerts.is_empty());
    for offline in [false, true] {
        fleet.client().set_alert("train", true).unwrap();
        if offline {
            fleet.client().shutdown().unwrap();
        }
        fleet.json(&["hide", "train"], 0);
        fleet.json(&["daemon", "start"], 0);
        assert!(fleet.client().set_alert("train", true).is_err());
        fleet.json(&["unhide", "train"], 0);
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
}

#[test]
fn stats_syncs_a_paused_stream_but_reset_does_not_wake_it() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.sample("train", 1024);
    fleet.json(&["status"], 0);
    fleet.wait_for("train.stream-paused");
    fleet.sample("train", 2048);
    fleet.wait_deferred("train-2048");
    let report = fleet.json(&["stats", "monitoring", "--period", "all"], 0);
    fleet.wait_for("train-2048.sent");
    let totals = &report["data"]["totals"];
    for key in ["upload", "download"] {
        assert!(totals[key].as_u64().unwrap() > 0);
    }
    fleet.wait_for("train.stream-paused");
    fleet.sample("train", 4096);
    fleet.wait_deferred("train-4096");
    fleet.json(&["stats", "--reset", "--yes"], 0);
    assert!(!fleet.0.path().join("train-4096.sent").exists());
    assert_eq!(fleet.sessions("train"), 1);
}

#[test]
fn monitoring_traffic_survives_restart_until_reset() {
    let fleet = Fleet::new();
    fleet.configure("Host train twin", r#"{"lazy_stream":false}"#);
    let start = || {
        fleet.json(&["daemon", "start"], 0);
        fleet.client()
    };
    let report = || fleet.json(&["stats", "monitoring", "--period", "all"], 0)["data"].clone();
    let mut client = start();
    fleet.sample("train", 1024);
    fleet.sample("twin", 2048);
    client.status(&[]).unwrap();
    assert!(report()["lifetime_bytes"].as_u64().unwrap() > 0);
    let reset = fleet.cli(&["stats", "--reset", "--yes"]).output().unwrap();
    assert!(reset.status.success());
    assert_eq!(report()["lifetime_bytes"], 0);

    // The SSH fixture appends one newline to each frame.
    let sample = "@fleetop:gpu\n@fleetop:system\nMemTotal: 4194304\n@fleetop:end";
    fleet.frame("train", sample);
    fleet.frame("twin", sample);
    let total = 2 * (sample.len() as u64 + 1);
    let start_wait = std::time::Instant::now();
    while report()["totals"]["download"] != total {
        assert!(start_wait.elapsed().as_secs() < 5, "wrong traffic total");
    }
    client.shutdown().unwrap();
    assert_eq!(report()["lifetime_bytes"], total);
    let train = fleet.json(
        &[
            "stats",
            "monitoring",
            "--period",
            "all",
            "--server",
            "train",
        ],
        0,
    );
    assert_eq!(train["data"]["totals"]["download"], total / 2);
    // Restart without new connections so even a single lost byte is visible.
    std::fs::write(fleet.0.path().join(".ssh/config"), "").unwrap();
    let client = start();
    assert_eq!(report()["lifetime_bytes"], total);
    fleet.json(&["stats", "--reset", "--yes"], 0);
    client.shutdown().unwrap();
    assert_eq!(report()["lifetime_bytes"], 0);
}

#[test]
fn disabling_lazy_stream_keeps_the_existing_session_streaming() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.sample("train", 1024);
    fleet.json(&["status"], 0);
    let change = |enabled| {
        let mut client = fleet.client();
        let mut frame = client.dashboard().next_frame().unwrap();
        frame.settings.lazy_stream = Some(enabled);
        client
            .commit(frame.settings_revision, frame.settings)
            .unwrap();
    };
    change(false);
    {
        let mut client = fleet.client();
        let revision = client.dashboard().next_frame().unwrap().settings_revision;
        // A compatible older desktop does not know this field.
        client
            .commit_layout(revision, &serde_json::json!({"theme":"light"}))
            .unwrap();
    }
    fleet.sample("train", 2048);
    fleet.wait_for("train-2048.sent");
    change(true);
    fleet.wait_for("train.stream-paused");
    fleet.sample("train", 4096);
    fleet.wait_deferred("train-4096");
    assert_eq!(fleet.sessions("train"), 1);
}

#[test]
fn dashboard_reopens_on_the_same_live_readings_and_trends() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.sample("train", 1024);
    let status = fleet.json(&["status"], 0);
    {
        let mut client = fleet.client();
        let frame = client.dashboard().next_frame().unwrap();
        let host = &frame.hosts[0];
        assert_eq!(
            status["data"]["servers"][0]["memory"]["total_mib"],
            host.ram.total_mib.unwrap()
        );
        assert_eq!(host.processes.as_ref().unwrap()[0].pid, 1);
        assert_eq!(host.gpus_used_by_login(), 1);
        // Finish this wake so the pause marker cannot belong to the earlier CLI exit.
        assert_eq!(
            client.status(&[]).unwrap().servers[0].memory.total_mib,
            Some(1024)
        );
    }
    fleet.wait_for("train.stream-paused");
    fleet.sample("train", 2048);
    fleet.wait_deferred("train-2048");
    let mut client = fleet.client();
    let mut feed = client.dashboard();
    let start = std::time::Instant::now();
    let mut frame = feed.next_frame().unwrap();
    while frame.hosts[0].ram.total_mib != Some(2048) {
        assert!(
            start.elapsed().as_secs() < 5,
            "missing deferred dashboard sample"
        );
        frame = feed.next_frame().unwrap();
    }
    assert_eq!(frame.hosts[0].gpus[0].memory_history.len(), 2);
    assert_eq!(fleet.sessions("train"), 1);
}

#[test]
fn shared_edits_wake_the_dashboard_and_survive_stale_preferences() {
    let fleet = Fleet::new();
    fleet.configure("Host train eval", r#"{"hidden":["eval"],"theme":"dark"}"#);
    fleet.sample("train", 1024);
    fleet.sample("eval", 2048);
    fleet.json(&["status"], 0);
    let mut viewer = fleet.client();
    let mut feed = viewer.dashboard();
    let initial = feed.next_frame().unwrap();
    let mut editor = fleet.client();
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
    let mut client = fleet.client();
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
    let mut client = fleet.client();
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
fn stats_reports_pending_history_when_a_collector_has_not_acknowledged() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.json(&["daemon", "start"], 0);
    fleet.wait_for("train.stream-paused");
    std::fs::write(fleet.0.path().join("train.hold-ready"), "").unwrap();
    let reply = fleet.json(&["stats", "monitoring"], 3);
    assert_eq!(reply["status"], "partial");
    assert_eq!(reply["errors"][0]["code"], "sync_pending");
    assert_eq!(reply["errors"][0]["alias"], "train");
    assert_eq!(reply["data"]["view"], "Monitoring");
    assert!(reply["data"].get("sync_pending").is_none());

    let other = fleet.json(&["stats", "monitoring", "--server", "eval"], 0);
    assert_eq!(other["status"], "success");
    std::fs::remove_file(fleet.0.path().join("train.hold-ready")).unwrap();
}
