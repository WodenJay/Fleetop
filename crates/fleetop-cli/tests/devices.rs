mod support;
use serde_json::json;
use support::Fleet;

const MIXED: &str = "@fleetop:gpu
0,H100,0,500,81920,Enabled,GPU-x
@fleetop:gpu-status 0
@fleetop:conditions
0,42,73.5,300,0,930,1500
@fleetop:process
gpu 0
job 0 1 300
job 0 2 -
job 0 3 40
job 0 4 30
job 0 5 20
@fleetop:source amd
0,MI250X,0,20,64000,-,die-a
@fleetop:gpu-status 0
@fleetop:conditions
0,-,0,-,[Not Supported],-,-
@fleetop:process
gpu 0
job 0 5 20
@fleetop:source ascend
0:1,910,0,0,32000
@fleetop:gpu-status 0
@fleetop:source tpu
0,v5,-,-,-
@fleetop:gpu-status 0
@fleetop:process
gpu 0
ps 1 lee 1 30
ps 2 lee 1 60
ps 3 sam 2 10
ps 5 pat 1 10
args 5 987 736c65657000
@fleetop:end";

#[test]
fn mixed_devices_keep_measured_totals_and_only_attribute_known_active_usage() {
    let fleet = Fleet::new();
    fleet.configure("Host train", r#"{"ignored":{"train":[{
        "user":"pat","program":"sleep",
        "command_hash":[114,13,76,215,134,21,14,107,53,34,21,247,149,168,111,32,229,205,207,59,129,86,9,149,98,177,209,36,228,113,193,176]
    }]}}"#);
    fleet.frame("train", MIXED);
    let free = fleet.json(&["free"], 0);
    assert_eq!(
        free["data"]["servers"],
        json!([
            {"alias":"train", "vendors":{"amd":["0"], "tpu":["0"]}}
        ])
    );
    let exact = fleet.json(&["free", "--min-memory", "63980MiB"], 0);
    assert_eq!(
        exact["data"]["servers"],
        json!([{"alias":"train", "vendors":{"amd":["0"]}}])
    );
    fleet.json(&["free", "--min-memory", "63981MiB", "--require-match"], 5);
    let result = fleet.json(&["devices"], 0);
    let rows = result["data"]["devices"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    let gpu = &rows[0];
    assert_eq!(
        gpu["users"],
        json!({
            "lee":{"memory_mib":300,"memory_complete":false,"oldest_process_seconds":60},
            "sam":{"memory_mib":40,"memory_complete":true,"oldest_process_seconds":10}
        })
    );
    assert_eq!(gpu["processes_complete"], true);
    assert_eq!(gpu["users_complete"], false);
    assert_eq!(gpu["unattributed_mib"], 160);
    assert_eq!(gpu["temperature_c"], 42);
    assert_eq!(gpu["power_w"], 73.5);
    assert_eq!(gpu["power_limit_w"], 300.0);
    assert_eq!(gpu["fan_percent"], 0);
    assert_eq!(gpu["compute_clock_mhz"], 930);
    assert_eq!(gpu["memory_clock_mhz"], 1500);
    assert_eq!(gpu["mig_enabled"], true);
    assert_eq!(rows[1]["ignored_process_count"], 1);
    assert_eq!(rows[1]["memory"]["used_mib"], 20);
    assert_eq!(rows[1]["occupancy"], "free");
    assert_eq!(rows[1]["users"], json!({}));
    assert_eq!(rows[1]["users_complete"], true);
    assert_eq!(rows[1]["power_w"], 0.0);
    assert!(rows[1]["fan_percent"].is_null());
    assert!(
        rows[1]["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["measurement"] == "fan" && d["code"] == "unsupported")
    );
    assert_eq!(rows[2]["id"], "0:1");
    assert_eq!(rows[2]["occupancy"], "unknown");
    assert_eq!(rows[2]["processes_complete"], false);
    assert!(rows[2]["users"].is_null());
    assert_eq!(rows[3]["occupancy"], "free");
    assert!(!result.to_string().contains("sleep"));
    let status = fleet.json(&["status", "--by-user"], 0);
    assert!(!status.to_string().contains("temperature_c"));
    assert!(
        status["data"]["servers"][0]["devices"][0]
            .get("users")
            .is_none()
    );
}

#[test]
fn filtered_devices_keep_their_own_sensor_and_process_details() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.frame("train", &MIXED.replace("job 0 5 20\n", ""));
    let result = fleet.json(&["devices", "--state", "free"], 0);
    let rows = result["data"]["devices"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["vendor"], "amd");
    assert_eq!(rows[0]["power_w"], 0.0);
    assert_eq!(rows[1]["vendor"], "tpu");
    assert_eq!(rows[1]["processes_complete"], true);
    assert!(rows[1]["power_w"].is_null());
}

#[test]
fn terminal_qualifies_local_indices_and_wide_includes_sensors_and_usage() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.frame("train", MIXED);
    let text = |args: &[&str]| {
        let output = fleet.cli(args).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout)
            .unwrap()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let compact = text(&["devices"]);
    for label in [
        "NVIDIA 0",
        "AMD 0",
        "Ascend 0:1",
        "TPU 0",
        "unknown",
        "500/81920",
    ] {
        assert!(compact.contains(label), "{compact}");
    }
    let wide = text(&["devices", "--wide"]);
    for label in [
        "MiB",
        "MHz",
        "MIG",
        "42",
        "73.5/300",
        "lee: 300+ MiB, 60s",
        "sam: 40 MiB, 10s",
        "unsupported",
    ] {
        assert!(wide.contains(label), "{wide}");
    }
    let help = text(&["devices", "-h"]);
    for flag in [
        "--fresh",
        "--timeout",
        "--count",
        "--require-match",
        "--wide",
        "--json",
    ] {
        assert!(help.contains(flag));
    }
    fleet.json(&["devices", "--by-user"], 2);
}

#[test]
fn sensor_failure_only_affects_devices_and_watch_recovers() {
    let fleet = Fleet::new();
    fleet.configure("Host train failed", "{}");
    fleet.frame(
        "failed",
        "@fleetop:gpu\n@fleetop:gpu-status 9\n@fleetop:end",
    );
    fleet.frame(
        "train",
        &MIXED.replace("0,42,73.5,300,0,930,1500", "query-failed denied"),
    );
    fleet.json(&["status", "train"], 0);
    let result = fleet.json(&["devices", "train"], 3);
    assert_eq!(result["errors"][0]["vendor"], "nvidia");
    assert_eq!(result["errors"][0]["alias"], "train");
    assert_eq!(result["data"]["devices"][1]["model"], "MI250X");
    fleet.frame("train", MIXED);
    let output = fleet
        .cli(&[
            "devices",
            "train",
            "--watch",
            "--count",
            "2",
            "--interval",
            "0.3",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(stdout.lines().count(), 2);
    let last: serde_json::Value = serde_json::from_str(stdout.lines().last().unwrap()).unwrap();
    assert_eq!(last["data"]["devices"][0]["temperature_c"], 42);
    assert_eq!(last["data"]["devices"].as_array().unwrap().len(), 4);
    let result = fleet.json(&["devices", "failed", "--timeout", "1"], 1);
    assert_eq!(result["errors"][0]["vendor"], "nvidia");
}

#[test]
fn devices_intersect_original_groups_and_pins_without_selecting_hidden_aliases() {
    let fleet = Fleet::new();
    fleet.configure(
        "Host train eval other hidden",
        r#"{
        "groups":[{"name":"Lab","aliases":["train","eval"]},{"name":"Cloud","aliases":["hidden"]}],
        "pins":["train","other","hidden"],"hidden":["hidden"]
    }"#,
    );
    fleet.sample("train", 1024);
    let args = [
        "devices",
        "--group",
        "Cloud",
        "--group",
        "Lab",
        "--pinned",
        "--timeout",
        "1",
    ];
    let result = fleet.json(&args, 0);
    let rows = result["data"]["devices"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|r| r["alias"] == "train"));
    fleet.json(&["devices", "--group", "Lab", "train"], 2);
    fleet.json(&["devices", "--group", "Cloud", "--require-match"], 5);
    assert_eq!(fleet.sessions("hidden"), 0);
}

#[test]
fn devices_share_one_live_inventory_and_distinguish_empty_from_failed() {
    let fleet = Fleet::new();
    fleet.configure("Host train cpu offline", "{}");
    fleet.sample("train", 1024);
    fleet.frame("cpu", "@fleetop:gpu\n@fleetop:gpu-status 127\n@fleetop:end");
    let result = fleet.json(&["devices", "train", "cpu"], 0);
    assert_eq!(result["command"], "devices");
    let rows = result["data"]["devices"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["alias"], "train");
    assert_eq!(rows[0]["id"], "0");
    assert_eq!(rows[0]["occupancy"], "free");
    assert_eq!(rows[1]["occupancy"], "taken");
    assert_eq!(
        fleet.json(&["devices", "cpu"], 0)["data"]["devices"],
        json!([])
    );
    fleet.json(&["devices", "cpu", "--require-match"], 5);
    fleet.json(&["devices", "offline"], 1);
    assert_eq!(fleet.json(&["devices"], 3)["errors"][0]["alias"], "offline");
    fleet.wait_for("train-1024");
    assert_eq!(fleet.sessions("train"), 1);
}
