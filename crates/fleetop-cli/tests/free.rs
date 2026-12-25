mod support;
use serde_json::json;
use support::Fleet;

const MIXED: &str = "@fleetop:gpu
0,H100,0,0,81920
1,H100,1,0,81920
2,H100,0,0,81920
@fleetop:gpu-status 0
@fleetop:conditions
query-failed denied
@fleetop:process
gpu 0
gpu 1
@fleetop:source tpu
0,v5,-,-,-
@fleetop:gpu-status 0
@fleetop:process
gpu 0
@fleetop:end";

#[test]
fn share_and_table_preserve_alias_order_and_qualify_mixed_devices() {
    let fleet = Fleet::new();
    fleet.configure(
        "Host lab train",
        r#"{"groups":[{"name":"Lab","aliases":["lab","train"]}],"pins":["lab"]}"#,
    );
    fleet.sample("lab", 1024);
    fleet.frame("train", MIXED);
    let text = |args: &[&str]| {
        let output = fleet.cli(args).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    assert_eq!(
        text(&["free", "train", "lab", "--share"]).trim(),
        "Available accelerators: train: NVIDIA 0, TPU 0; lab: NVIDIA 0"
    );
    assert_eq!(
        text(&["free", "train", "lab"])
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
        "Alias Vendor Device train NVIDIA 0 train TPU 0 lab NVIDIA 0"
    );
    assert_eq!(
        text(&[
            "free",
            "--group",
            "Lab",
            "--pinned",
            "--share",
            "--watch",
            "--count",
            "2",
            "--interval",
            "0.05"
        ])
        .lines()
        .collect::<Vec<_>>(),
        ["Available GPU: lab: GPU0"; 2]
    );
    assert_eq!(
        fleet.json(&["free", "lab"], 0)["data"]["servers"],
        json!([{"alias":"lab","vendors":{"nvidia":["0"]}}])
    );
    fleet.json(&["free", "--share"], 2);
    fleet.wait_for("lab-1024");
    assert_eq!(fleet.sessions("lab"), 1);
}

#[test]
fn conditional_alert_tracks_free_across_failed_samples_and_restart() {
    let fleet = Fleet::new();
    fleet.configure("Host H100-lab", "{}");
    let filters = [
        "--model",
        "h100",
        "--min-count",
        "4",
        "--min-memory",
        "79GiB",
    ];
    let add = [&["alert", "add", "H100-lab"][..], &filters].concat();
    let pending = fleet.json(&add, 0)["data"].clone();
    assert_eq!(pending["state"], "waiting");
    let sample = "@fleetop:gpu
0,H100,0,1024,81920
1,H100,0,0,81920
2,H100,0,0,81920
3,H100,0,0,81920
4,A100,0,0,81920
5,H100,0,-,81920
6,H100,1,0,81920
@fleetop:gpu-status 0
@fleetop:process
gpu 0
gpu 1
gpu 2
gpu 3
gpu 4
gpu 5
gpu 6
@fleetop:source amd
0,H100,0,0,81920
@fleetop:gpu-status 0
@fleetop:process
gpu 0
@fleetop:end";
    let split = sample.replace("1024", "1025");
    fleet.frame("H100-lab", &split);
    fleet.json(&[&["free", "--require-match"][..], &filters].concat(), 5);
    fleet.json(&["daemon", "restart"], 0);
    assert_eq!(fleet.json(&add, 0)["data"], pending);
    let mut client = fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
        .unwrap()
        .unwrap();
    fleet.json(&[&["free", "--require-match"][..], &filters].concat(), 5);
    let mut feed = client.dashboard();
    feed.next_frame().unwrap();
    let changed = sample.replace("3,H100", "7,H100").replace("gpu 3", "gpu 7");
    let failed = sample.replace("gpu 3\n", "");
    for (frame, expected, triggered) in [
        (sample, json!(["0", "1", "2", "3"]), false),
        (&failed, json!(null), false),
        (sample, json!(["0", "1", "2", "3"]), false),
        (&changed, json!(["0", "1", "2", "7"]), true),
    ] {
        fleet.frame("H100-lab", frame);
        let alert = feed.next_frame().unwrap().alerts.remove(0);
        let free = fleet.json(&[&["free"][..], &filters].concat(), 0);
        assert_eq!(free["data"]["servers"][0]["vendors"]["nvidia"], expected);
        assert_eq!(alert.triggered.is_some(), triggered);
        if let Some(trigger) = alert.triggered {
            assert_eq!(
                trigger.device_labels(),
                "NVIDIA 0, NVIDIA 1, NVIDIA 2, NVIDIA 7"
            );
        }
    }
    fleet.json(&["daemon", "restart"], 0);
    let completed = fleet.json(&["alert", "list"], 0);
    assert_eq!(completed["data"]["alerts"][0]["state"], "triggered");
    let text = String::from_utf8(fleet.cli(&["alert", "list"]).output().unwrap().stdout).unwrap();
    for part in ["h100", "4", "79 GiB"] {
        assert!(text.contains(part), "{text}");
    }
}

#[test]
fn minimum_count_never_pools_servers_or_vendors() {
    let fleet = Fleet::new();
    fleet.configure("Host train lab pair", "{}");
    fleet.frame("train", MIXED);
    fleet.sample("lab", 1024);
    fleet.frame("pair", &MIXED.replace("1,H100,1", "1,H100,0"));
    let empty = fleet.json(
        &[
            "free",
            "train",
            "lab",
            "--min-count",
            "2",
            "--require-match",
        ],
        5,
    );
    assert_eq!(empty["data"]["servers"], json!([]));
    let result = fleet.json(&["free", "--min-count", "2"], 0);
    assert_eq!(
        result["data"]["servers"],
        json!([{"alias":"pair","vendors":{"nvidia":["0","1"]}}])
    );
}

#[test]
fn shared_watch_counts_only_matching_devices_with_enough_remaining_memory() {
    let fleet = Fleet::new();
    fleet.configure("Host H100-lab", "{}");
    fleet.frame(
        "H100-lab",
        "@fleetop:gpu
0,H100,0,1024,81920
1,A100,0,0,81920
2,H100,0,1025,81920
3,H100,0,0,81920
@fleetop:gpu-status 0
@fleetop:process
gpu 0
gpu 1
gpu 2
gpu 3
@fleetop:end",
    );
    let args = [
        "free",
        "H100-lab",
        "--vendor",
        "nvidia",
        "--model",
        "h100",
        "--min-memory",
        "79GiB",
    ];
    fleet.json(
        &[&args[..], &["--min-count", "3", "--require-match"]].concat(),
        5,
    );
    let output = fleet
        .cli(&args)
        .args([
            "--min-count",
            "2",
            "--watch",
            "--count",
            "2",
            "--interval",
            "0.05",
            "--share",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["Available GPU: H100-lab: GPU0 3"; 2]
    );
}

#[test]
fn invalid_thresholds_are_reported_with_other_argument_errors() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    for value in ["64", "0MiB", "18446744073709551615GiB", "-2GiB"] {
        let result = fleet.json(
            &[
                "free",
                "--min-count",
                "0",
                "--min-memory",
                value,
                "--vendor",
                "bad",
            ],
            2,
        );
        let errors = result["errors"].as_array().unwrap();
        assert_eq!(errors.len(), 3, "{errors:?}");
        for flag in ["--min-count", "--min-memory", "--vendor"] {
            assert!(
                errors
                    .iter()
                    .any(|e| e["message"].as_str().unwrap().contains(flag))
            );
        }
    }
}

#[test]
fn memory_failure_matters_only_when_requested() {
    let fleet = Fleet::new();
    fleet.configure("Host train mixed", "{}");
    let denied = "@fleetop:gpu\n0,H100,0,[Insufficient Permissions],81920\n@fleetop:gpu-status 0\n@fleetop:process\ngpu 0\n@fleetop:end";
    fleet.frame("train", denied);
    fleet.frame("mixed", &denied.replace("@fleetop:end", "@fleetop:source amd\n0,MI250,90,0,64000\n@fleetop:gpu-status 0\n@fleetop:process\ngpu 0\n@fleetop:end"));
    fleet.json(&["free", "--require-match"], 0);
    fleet.json(&["free", "mixed", "--min-memory", "1GiB"], 3);
    let failed = fleet.json(&["free", "train", "--min-memory", "1GiB"], 1);
    assert_eq!(failed["errors"][0]["vendor"], "nvidia");
}

#[test]
fn free_distinguishes_empty_from_failed_and_drops_disconnected_samples() {
    let fleet = Fleet::new();
    fleet.configure("Host lab busy denied failed", "{}");
    fleet.sample("lab", 1024);
    fleet.frame("busy", "@fleetop:gpu\n0,H100,1,0,81920\n@fleetop:gpu-status 0\n@fleetop:process\ngpu 0\n@fleetop:end");
    fleet.frame("denied", "@fleetop:gpu\n0,H100,0,0,81920\n@fleetop:gpu-status 0\n@fleetop:process\nquery-failed denied\n@fleetop:end");
    fleet.frame(
        "failed",
        "@fleetop:gpu\n@fleetop:gpu-status 9\n@fleetop:end",
    );
    let partial = fleet.json(&["free"], 3);
    assert_eq!(
        partial["data"]["servers"],
        json!([{"alias":"lab","vendors":{"nvidia":["0"]}}])
    );
    assert_eq!(partial["errors"][0]["alias"], "denied");
    assert_eq!(partial["errors"][0]["vendor"], "nvidia");
    assert!(
        partial["errors"][0]["message"]
            .as_str()
            .unwrap()
            .contains("permission denied")
    );
    fleet.json(&["free", "failed"], 1);
    fleet.json(&["status", "failed", "--vendor", "nvidia"], 3);
    fleet.json(
        &["status", "failed", "--vendor", "amd", "--require-match"],
        5,
    );
    fleet.json(&["free", "denied"], 1);
    fleet.json(&["free", "busy"], 0);
    fleet.json(&["free", "busy", "--require-match"], 5);
    fleet.frame("lab", "disconnect");
    fleet.json(&["free", "lab", "--fresh", "--timeout", "1"], 1);
    let stale = fleet.json(
        &["free", "lab", "busy", "--timeout", "0.3", "--require-match"],
        3,
    );
    assert_eq!(stale["data"]["servers"], json!([]));
    assert_eq!(stale["errors"][0]["alias"], "lab");
    assert!(
        stale["errors"][0]["message"]
            .as_str()
            .unwrap()
            .contains("stale")
    );
}
