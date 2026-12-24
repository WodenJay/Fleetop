mod support;
use support::Fleet;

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
        &["daemon"],
        &["daemon", "status"],
        &["daemon", "start"],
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
