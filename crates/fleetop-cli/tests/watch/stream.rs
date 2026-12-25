use crate::child::SpawnGuarded;
use crate::support::Fleet;
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::process::Stdio;
use std::time::{Duration, Instant};

#[test]
fn metric_deadline_includes_rediscovery_and_preserves_fast_peers() {
    use std::fs;
    let fleet = Fleet::new();
    fleet.configure("Host stable slow", "{}");
    fleet.sample("stable", 4096);
    fleet.sample("slow", 1024);
    fleet.json(&["status"], 0);
    fs::write(fleet.0.path().join("slow.slow"), "").unwrap();
    fs::write(
        fleet.0.path().join(".ssh/config"),
        "Host stable slow\n# edit",
    )
    .unwrap();
    let start = Instant::now();
    let report = fleet.json(&["status", "stable", "slow", "--timeout", "0.4"], 3);
    assert!(start.elapsed() < Duration::from_millis(1500));
    assert_eq!(report["errors"][0]["code"], "timeout");
    assert_eq!(report["errors"][0]["alias"], "slow");
    assert_eq!(report["data"]["summary"]["online"], 1);
}

#[test]
fn fresh_watch_never_reuses_a_sample_from_before_its_timeout() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.sample("train", 1024);
    fleet.json(&["status"], 0);
    let output = fleet
        .cli(&[
            "status",
            "--watch",
            "--fresh",
            "--timeout",
            "0.1",
            "--count",
            "2",
            "--interval",
            "0.05",
            "--json",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let text = String::from_utf8(output.stdout).unwrap();
    assert_eq!(text.lines().count(), 2);
    for line in text.lines() {
        let frame: Value = serde_json::from_str(line).unwrap();
        assert_eq!(frame["data"]["summary"]["online"], 0);
        assert_eq!(frame["errors"][0]["code"], "timeout");
    }
    assert_eq!(fleet.sessions("train"), 1);
}

#[test]
fn independent_watches_repeat_complete_frames_and_share_collection() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.sample("train", 1024);
    let mut slow = fleet
        .cli(&["status", "--watch", "--count", "2", "--json"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn_guarded();
    let mut lines = BufReader::new(slow.stdout.take().unwrap()).lines();
    let mut read = || serde_json::from_str::<Value>(&lines.next().unwrap().unwrap()).unwrap();
    let first = read();
    let start = Instant::now();
    assert_eq!(first["data"]["servers"][0]["memory"]["total_mib"], 1024);
    let fast = fleet
        .cli(&["status", "--watch", "--interval=0.05", "--count", "3"])
        .output()
        .unwrap();
    assert!(fast.status.success() && fast.stderr.is_empty());
    let text = String::from_utf8(fast.stdout).unwrap();
    assert!(!text.contains('\x1b'));
    for field in ["Alias", "train", "1 online", "1 free"] {
        assert_eq!(text.matches(field).count(), 3, "{text}");
    }
    assert!(start.elapsed() >= Duration::from_millis(90));
    fleet.sample("train", 2048);
    let second = read();
    assert!(start.elapsed() >= Duration::from_millis(850));
    assert_eq!(second["data"]["servers"][0]["memory"]["total_mib"], 2048);
    assert_eq!(second["data"]["summary"]["online"], 1);
    assert!(lines.next().is_none());
    let result = slow.wait_with_output().unwrap();
    assert!(result.status.success() && result.stderr.is_empty());
    assert_eq!(fleet.sessions("train"), 1);
}

#[test]
fn a_closed_reader_ends_only_its_watch_without_a_panic() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.sample("train", 1024);
    for format in ["--json", "--wide"] {
        let mut watch = fleet
            .cli(&[
                "status",
                "--watch",
                "--count",
                "5",
                "--interval",
                "0.05",
                format,
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn_guarded();
        let first = BufReader::new(watch.stdout.take().unwrap())
            .lines()
            .next()
            .unwrap()
            .unwrap();
        assert!(!first.is_empty());
        let output = watch.wait_with_output().unwrap();
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{output:?}"
        );
    }
    assert_eq!(fleet.json(&["daemon", "status"], 0)["data"]["connected"], 1);
    assert_eq!(fleet.sessions("train"), 1);
}

#[test]
fn watch_follows_ssh_recovery_but_does_not_revive_exhausted_servers() {
    let fleet = Fleet::new();
    fleet.configure("Host train offline", "{}");
    fleet.sample("train", 1024);
    let mut watch = fleet
        .cli(&[
            "status",
            "--watch",
            "--json",
            "--interval",
            "0.05",
            "--count",
            "35",
        ])
        .env("FLEETOP_TEST_RETRY_MS", "300")
        .env("FLEETOP_TEST_STREAM", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn_guarded();
    let mut frames = BufReader::new(watch.stdout.take().unwrap())
        .lines()
        .map(|line| serde_json::from_str::<Value>(&line.unwrap()).unwrap());
    let first = frames.next().unwrap();
    assert_eq!(first["status"], "partial");
    fleet.frame("train", "disconnect");
    let outage = frames.find(|f| f["status"] == "error").unwrap();
    assert_eq!(outage["data"]["summary"]["online"], 0);
    fleet.sample("train", 4096);
    let recovered = frames.last().unwrap();
    assert_eq!(recovered["status"], "partial");
    assert_eq!(recovered["data"]["servers"][0]["memory"]["total_mib"], 4096);
    assert_eq!(recovered["data"]["servers"][1]["retries_exhausted"], true);
    let output = watch.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(3));
    assert!(output.stderr.is_empty());
    assert_eq!(fleet.sessions("train"), 2);
    assert_eq!(fleet.sessions("offline"), 3);
}

#[test]
fn watch_reports_invalid_inputs_and_mode_conflicts_together() {
    let fleet = Fleet::new();
    let result = fleet.json(
        &["status", "--interval", "NaN", "--count", "0", "missing"],
        2,
    );
    let messages = result["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["message"].as_str().unwrap())
        .collect::<Vec<_>>();
    for option in ["--interval", "--count"] {
        assert!(
            messages
                .iter()
                .any(|m| m.contains(option) && m.contains("--watch")),
            "{messages:?}"
        );
        assert!(
            messages
                .iter()
                .any(|m| m.contains(option) && m.contains("positive"))
        );
    }
    assert!(messages.iter().any(|m| m.contains("missing")));
    assert_eq!(
        fleet.json(&["daemon", "status"], 0)["data"]["running"],
        false
    );
}
