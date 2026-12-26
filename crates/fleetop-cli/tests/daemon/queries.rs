use crate::support::Fleet;

#[test]
fn single_resource_queries_omit_disabled_metrics_and_refuse_specialized_queries() {
    let fleet = Fleet::new();
    fleet.configure("Host train", r#"{"monitoring":"cpu_only"}"#);
    fleet.sample("train", 1024);
    let disabled = fleet.json(&["free"], 1);
    assert_eq!(disabled["errors"][0]["code"], "monitoring_disabled");
    assert!(
        disabled["errors"][0]["message"]
            .as_str()
            .unwrap()
            .contains("Settings")
    );
    assert_eq!(fleet.sessions("train"), 0);
    let status = fleet.json(&["status"], 0);
    let row = &status["data"]["servers"][0];
    assert!(row.get("devices").is_none());
    assert!(row.get("cpu_percent").is_some());
    assert_eq!(row["memory"]["total_mib"], 1024);
    let inspect = fleet.json(&["inspect", "train", "--history"], 0);
    for key in ["devices", "jobs", "processes", "diagnostics"] {
        assert!(inspect["data"].get(key).is_none(), "{key}");
    }
    assert!(inspect["data"]["history"].get("devices").is_none());

    fleet.set_monitoring(fleetop_core::daemon::Monitoring::GpuOnly);
    let inspect = fleet.json(&["inspect", "train", "--history"], 0);
    let data = &inspect["data"];
    for key in ["cores", "load", "cpu_percent"] {
        assert!(data.get(key).is_none(), "{key}");
    }
    assert!(data["history"].get("cpu_percent").is_none());
    assert_eq!(data["jobs"][0]["pid"], 1);
    assert!(data["jobs"][0].get("cpu_percent").is_none());
    assert_eq!(data["memory"]["total_mib"], 1024);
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
fn reconnect_at_an_expired_deadline_shares_the_timer_attempt() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    // The first session disconnects once. Hold the retry open until the
    // reconnect request has competed with its immediately due timer.
    fleet.frame("train", "disconnect");
    let start = fleet
        .cli(&["daemon", "start"])
        .env("FLEETOP_TEST_STREAM", "1")
        .env("FLEETOP_TEST_RETRY_MS", "0")
        .output()
        .unwrap();
    assert!(start.status.success());
    let mut client = fleet.client();
    let mut feed = client.dashboard();
    let started = std::time::Instant::now();
    while feed.next_frame().unwrap().hosts[0].failure.is_none() {
        assert!(started.elapsed().as_secs() < 5);
    }
    let rows = fleet
        .client()
        .reconnect_and_wait(vec!["train".into()])
        .unwrap();
    assert!(rows[0].outcome == fleetop_core::daemon::Outcome::Connecting);
    fleet.sample("train", 1024);
    assert_eq!(fleet.client().status(&[]).unwrap().summary.online, 1);
    assert_eq!(fleet.sessions("train"), 2);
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
    fleet.configure("Host train x y", r#"{"hidden":["x","y"]}"#);
    fleet.sample("train", 1024);
    fleet.json(&["status"], 0);
    let fresh = |alias| fleet.json(&["status", "train", alias, "--fresh", "--timeout", "5"], 0);
    std::thread::scope(|scope| {
        // Each hidden alias starts only after its query has set the freshness cutoff.
        let a = scope.spawn(|| fresh("x"));
        let b = scope.spawn(|| fresh("y"));
        fleet.wait_for("x.sessions");
        fleet.wait_for("y.sessions");
        // A normal query also waits for the shared stream to finish waking.
        fleet.json(&["status"], 0);
        fleet.sample("x", 1024);
        fleet.sample("y", 1024);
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

fn paused_with_sample() -> Fleet {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.sample("train", 1024);
    fleet.json(&["status"], 0);
    fleet.wait_for("train.stream-paused");
    fleet.sample("train", 2048);
    fleet.wait_deferred("train-2048");
    fleet
}

#[test]
fn fresh_ignores_an_in_flight_sample_from_before_the_pause() {
    let fleet = paused_with_sample();
    std::fs::write(fleet.0.path().join("train.in-flight"), "").unwrap();
    let result = fleet.json(&["status", "--fresh", "--timeout", "0.3"], 1);
    assert_eq!(result["errors"][0]["code"], "timeout");
}

#[test]
fn deferred_samples_keep_their_age_and_cannot_satisfy_fresh() {
    let fleet = paused_with_sample();
    let result = fleet.json(&["status", "--fresh", "--timeout", "0.2"], 1);
    assert_eq!(result["errors"][0]["code"], "timeout");
    let normal = fleet.json(&["status"], 0);
    assert_eq!(normal["data"]["servers"][0]["memory"]["total_mib"], 2048);
    assert_eq!(
        normal["data"]["servers"][0]["last_sample_at"],
        result["data"]["servers"][0]["last_sample_at"]
    );
}

#[test]
fn lazy_stream_resumes_the_latest_reading_without_reconnecting() {
    let fleet = paused_with_sample();

    let mut a = fleet.client();
    let mut b = fleet.client();
    assert_eq!(
        a.status(&[]).unwrap().servers[0].memory.total_mib,
        Some(2048)
    );
    drop(a);
    fleet.sample("train", 4096);
    fleet.wait_for("train-4096.sent");
    assert_eq!(
        b.status(&[]).unwrap().servers[0].memory.total_mib,
        Some(4096)
    );
    drop(b);
    fleet.wait_for("train.stream-paused");
    assert_eq!(fleet.sessions("train"), 1);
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
    let mut client = fleet.client();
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
