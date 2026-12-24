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
