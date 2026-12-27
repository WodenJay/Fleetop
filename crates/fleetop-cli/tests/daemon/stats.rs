use crate::support::Fleet;

#[test]
fn stats_reports_syntax_and_report_errors_together() {
    let fleet = Fleet::new();
    let result = fleet.json(
        &[
            "stats",
            "monitoring",
            "--bad",
            "--hourly",
            "--devices",
            "--model",
            "H100",
            "--sort",
            "hours",
            "--ascending",
            "--descending",
            "--free-cards",
            "0",
            "--offset",
            "bad",
            "--from",
            "2024-02-30",
            "--to",
            "invalid",
        ],
        2,
    );
    let errors = result["errors"].as_array().unwrap();
    for flag in [
        "--bad",
        "--hourly",
        "--devices",
        "--model",
        "--sort",
        "--ascending",
        "--free-cards",
        "positive integer",
        "--offset",
        "--from",
        "--to",
    ] {
        assert!(
            errors
                .iter()
                .any(|error| error["message"].as_str().unwrap().contains(flag)),
            "{result}"
        );
    }
}

#[test]
fn invalid_periods_fail_before_connecting_to_an_incompatible_daemon() {
    let fleet = Fleet::new();
    fleet.configure("", "{}");
    fleet.json(&["daemon", "start"], 0);
    std::fs::write(fleet.0.path().join("incompatible"), "2.0.0").unwrap();
    for period in [
        ["--period", "today", "--offset", "1"],
        ["--from", "1900-01-01", "--to", "2001-01-01"],
        ["--period", "all", "--offset", "1"],
    ] {
        let output = fleet
            .cli(&["stats", "--json"])
            .args(period)
            .env("FLEETOP_TEST_OLD_CLIENT", "1")
            .output()
            .unwrap();
        let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(output.status.code(), Some(2), "{period:?}: {result}");
        assert_eq!(result["errors"][0]["code"], "invalid_argument");
    }
}

#[test]
fn monitoring_shows_directions_coverage_and_saved_history() {
    let fleet = Fleet::new();
    fleet.configure("", "{}");
    let result = fleet.cli(&["stats", "monitoring"]).output().unwrap();
    assert!(result.status.success());
    let text = String::from_utf8(result.stdout).unwrap();
    for label in [
        "Upload",
        "Download",
        "Coverage",
        "Lifetime",
        "Storage",
        "0 KB",
        "Incomplete",
    ] {
        assert!(text.contains(label), "{text}");
    }
}

#[test]
fn samples_reach_personal_details_rankings_and_filtered_exports() {
    let fleet = Fleet::new();
    fleet.configure("Host train", r#"{"lazy_stream":false}"#);
    let sample = "@fleetop:gpu\n0,H100,90,100,81920\n1,A100,60,200,81920\n@fleetop:gpu-status 0\n@fleetop:process\ngpu 0\ngpu 1\njob 0 1 100\njob 1 2 200\nps 1 lee 0 30\nps 2 ada 0 30\n@fleetop:end";
    fleet.frame("train", sample);
    fleet.json(&["status"], 0);
    // A second observation closes the first interval, even on a one-second clock.
    std::thread::sleep(std::time::Duration::from_secs(1));
    fleet.frame("train", &sample.replace("90,100", "91,100"));
    let start = std::time::Instant::now();
    loop {
        let me = fleet.json(&["stats", "--period", "all"], 0);
        if me["data"]["totals"]["card_seconds"].as_u64().unwrap() > 0 {
            assert_eq!(me["data"]["models"][0]["name"], "H100");
            break;
        }
        assert!(start.elapsed().as_secs() < 5, "{me}");
    }
    fleet.client().shutdown().unwrap();
    let board = fleet.json(
        &[
            "stats",
            "leaderboard",
            "--sort",
            "name",
            "--descending",
            "--period",
            "all",
        ],
        0,
    );
    assert_eq!(board["data"]["users"][1]["name"], "ada");
    assert_eq!(board["data"]["users"][0]["me"], true);
    let detail = [
        "stats", "--period", "all", "--server", "train", "--user", "ada", "--model", "A100",
    ];
    let person = fleet.json(&detail, 0);
    assert_eq!(person["data"]["servers"][0]["devices"][0]["model"], "A100");
    let output = fleet.cli(&detail).arg("--csv").output().unwrap();
    assert!(output.status.success());
    let csv = String::from_utf8(output.stdout).unwrap();
    assert!(
        csv.contains("train") && csv.contains("A100") && !csv.contains("H100"),
        "{csv}"
    );
    let text = fleet
        .cli(&[
            "stats",
            "fleet",
            "--period",
            "all",
            "--devices",
            "--daily",
            "--hourly",
            "--wide",
        ])
        .output()
        .unwrap();
    let text = String::from_utf8(text.stdout).unwrap();
    for label in [
        "H100",
        "A100",
        "train",
        "Occupancy",
        "Efficiency",
        "Availability",
        "CPU",
        "Device",
    ] {
        assert!(text.contains(label), "{text}");
    }
    fleet.json(&["stats", "--reset", "--yes"], 0);
    assert_eq!(
        fleet.json(&["stats", "--period", "all"], 0)["data"]["totals"]["card_seconds"],
        0
    );
}

#[test]
fn stats_queries_and_confirmed_reset_work_without_monitoring() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.json(&["usage"], 2);
    let me = fleet.json(&["stats"], 0);
    assert_eq!(me["command"], "stats");
    assert_eq!(me["data"]["view"], "Me");
    assert_eq!(me["data"]["totals"]["card_seconds"], 0);
    let report = fleet.json(
        &[
            "stats",
            "fleet",
            "--from",
            "2024-02-28",
            "--to",
            "2024-02-29",
            "--offset",
            "-1",
            "--free-cards",
            "2",
        ],
        0,
    );
    let range = &report["data"]["range"];
    assert_eq!(
        fleetop_core::stats::date(range["start"].as_i64().unwrap()),
        "2024-02-26"
    );
    assert_eq!(
        fleetop_core::stats::date(range["end"].as_i64().unwrap()),
        "2024-02-28"
    );
    for invalid in [
        &["--yes"][..],
        &["--reset"],
        &["--reset", "--yes", "--server", "train"],
        &["monitoring", "--reset", "--yes"],
        &["--open-folder", "--reset", "--yes"],
        &["--period", "invalid"],
        &["--from", "2024-02-30", "--to", "2024-03-01"],
        &["--from", "2024-03-01", "--to", "2024-02-29"],
        &["--ascending", "--descending"],
        &["--from", "2024-01-01"],
        &["--to", "2024-01-02"],
        &["--period", "all", "--offset", "1"],
        &["fleet", "--free-cards", "0"],
        &["monitoring", "--model", "H100"],
        &["fleet", "--user", "lee"],
        &["leaderboard", "--sort", "bytes"],
        &["--csv"],
        &["--server"],
    ] {
        let args = [&["stats"][..], invalid].concat();
        assert_eq!(
            fleet.json(&args, 2)["errors"][0]["code"],
            "invalid_argument",
            "{args:?}"
        );
    }
    assert_eq!(
        fleet.json(&["stats", "--reset", "--yes"], 0)["data"]["reset"],
        true
    );
    assert_eq!(
        fleet.json(&["daemon", "status"], 0)["data"]["running"],
        false
    );
    assert_eq!(fleet.sessions("train"), 0);
}

#[test]
fn truncated_history_stays_visible_after_shutdown_until_reset() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.json(&["daemon", "start"], 0);
    fleet.wait_for("train.stream-paused");
    std::fs::write(
        fleet.0.path().join("train.history"),
        "@fleetop:truncated 10000 30000",
    )
    .unwrap();
    fleet.json(&["daemon", "stop"], 0);
    let args = ["stats", "monitoring", "--period", "all"];
    let report = fleet.json(&args, 0);
    let data = &report["data"];
    assert_eq!(data["totals"]["history_truncated"], true);
    assert_eq!(data["servers"][0]["totals"]["observed_seconds"], 0);
    let output = fleet.cli(&args).output().unwrap();
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .contains("History truncated")
    );
    fleet.json(&["stats", "--reset", "--yes"], 0);
    assert_eq!(
        fleet.json(&args, 0)["data"]["totals"]["history_truncated"],
        false
    );
}

#[test]
fn stopping_a_paused_collector_flushes_once_and_reset_rejects_late_history() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    let archive = "@fleetop:state\n@fleetop:gpu\n@fleetop:source nvidia\n0,A100,-,-,81920\n@fleetop:gpu-status 0\n@fleetop:process\ngpu 0\njob 0 1 -\njob 0 2 -\nps 1 lee - -\n@fleetop:end\n@fleetop:points\n10000 0 0,100,41,60\n20000 0 0,100,40,60\n30000 0 0,100,40,60";
    let queue = || {
        fleet.json(&["daemon", "start"], 0);
        fleet.wait_for("train.stream-paused");
        std::fs::write(fleet.0.path().join("train.history"), archive).unwrap();
    };
    queue();
    fleet.json(&["daemon", "stop"], 0);
    let report = fleet.json(&["stats", "--period", "all"], 0);
    let totals = &report["data"]["totals"];
    assert_eq!(totals["card_seconds"], 20);
    assert_eq!(totals["exclusive_seconds"], 0);
    queue();
    fleet.json(&["stats", "--reset", "--yes"], 0);
    let reset = fleet.json(&["stats", "--period", "all"], 0);
    assert_eq!(reset["data"]["totals"]["card_seconds"], 0);
    assert!(!fleet.0.path().join("train.history").exists());
}
