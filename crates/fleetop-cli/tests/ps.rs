mod support;
use serde_json::json;
use support::Fleet;

#[test]
fn sorts_visible_jobs_in_desktop_directions() {
    let fleet = Fleet::new();
    fleet.configure("Host train", r#"{"ignored":{"train":[{
        "user":"pat","program":"sleep",
        "command_hash":[114,13,76,215,134,21,14,107,53,34,21,247,149,168,111,32,229,205,207,59,129,86,9,149,98,177,209,36,228,113,193,176]
    }]}}"#);
    fleet.frame(
        "train",
        "@fleetop:gpu
2,T4,0,300,16000
10,T4,0,200,16000
@fleetop:gpu-status 0
@fleetop:process
gpu 2
gpu 10
job 10 2 140
job 2 11 100
job 10 11 50
job 2 5 30
ps 2 zoe 50 10
ps 11 lee 30 20
ps 5 pat 5 30
args 2 1 7a00
args 11 1 6100
args 5 987 736c65657000
@fleetop:end",
    );
    for (key, first) in [
        ("user", 11),
        ("pid", 2),
        ("device", 11),
        ("memory", 11),
        ("cpu", 2),
        ("runtime", 11),
        ("command", 11),
    ] {
        let response = fleet.json(&["ps", "--sort", key], 0);
        let jobs = response["data"]["jobs"].as_array().unwrap();
        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs[0]["pid"], first, "{key}");
    }
    let invalid = fleet.json(&["ps", "--sort", "invalid", "--count", "0"], 2);
    assert!(invalid["errors"].as_array().unwrap().len() >= 2);
}

#[test]
fn requested_process_evidence_distinguishes_partial_empty_and_unavailable() {
    let fleet = Fleet::new();
    fleet.configure("Host mixed empty denied limited", "{}");
    let gpu = "@fleetop:gpu\n0,T4,0,100,16000\n@fleetop:gpu-status 0\n@fleetop:process";
    let denied = "query-failed denied 0";
    fleet.frame("denied", &format!("{gpu}\n{denied}\n@fleetop:end"));
    fleet.frame("empty", &format!("{gpu}\ngpu 0\n@fleetop:end"));
    fleet.frame("limited", &format!("{gpu}\njob 0 4 80\n@fleetop:end"));
    fleet.frame("mixed", &format!("{gpu}\ngpu 0\njob 0 4 80\n@fleetop:source amd\n0,MI250X,0,300,64000,-,die-a\n@fleetop:gpu-status 0\n@fleetop:process\n{denied}\n@fleetop:end"));
    let partial = fleet.json(&["ps", "mixed"], 3);
    assert_eq!(partial["errors"][0]["vendor"], "amd");
    assert_eq!(partial["data"]["jobs"][0]["memory_mib"], 80);
    assert_eq!(partial["data"]["servers"][0]["processes"], "partial");
    let failed = fleet.json(&["ps", "denied", "--require-match"], 1);
    assert_eq!(failed["errors"][0]["alias"], "denied");
    assert!(failed["data"]["jobs"].is_null());
    let limited = fleet.json(&["ps", "limited"], 3);
    assert_eq!(limited["data"]["jobs"][0]["pid"], 4);
    let empty = fleet.json(&["ps", "empty", "--require-match"], 5);
    assert_eq!(empty["data"]["jobs"], json!([]));
    fleet.json(&["ps", "empty", "denied"], 3);
}

#[test]
fn jobs_keep_server_local_pids_and_device_memory_without_disclosing_arguments() {
    let fleet = Fleet::new();
    fleet.configure(
        "Host train eval",
        r#"{"groups":[{"name":"Lab","aliases":["train","eval"]}],"pins":["train"]}"#,
    );
    fleet.sample("eval", 1024);
    fleet.frame(
        "train",
        "@fleetop:gpu
0,T4,90,500,16000
1,T4,10,200,16000
@fleetop:gpu-status 0
@fleetop:process
gpu 0
gpu 1
job 0 1 300
job 1 1 -
ps 1 lee 12.5 45
args 1 777 2f62696e2f72756e0073656372657400
@fleetop:end",
    );
    let response = fleet.json(&["ps", "train", "eval"], 0);
    let jobs = response["data"]["jobs"].as_array().unwrap();
    assert_eq!(jobs.len(), 2);
    let train = jobs.iter().find(|job| job["alias"] == "train").unwrap();
    assert_eq!(
        train,
        &json!({"alias":"train", "pid":1,"user":"lee", "cpu_percent":12.5,
        "runtime_seconds":45,"program":"run", "memory_mib":null, "devices":[
            {"vendor":"nvidia","id":"0","memory_mib":300},
            {"vendor":"nvidia","id":"1","memory_mib":null}]})
    );
    assert!(!response.to_string().contains("secret"));
    let status = fleet.json(&["status", "--by-user"], 0).to_string();
    assert!(!status.contains("secret") && !status.contains("jobs"));
    let searched = fleet.json(&["ps", "--search", "SeCrEt"], 0);
    assert_eq!(searched["data"]["jobs"], json!([train]));
    assert!(!searched.to_string().contains("secret"));
    let scoped = fleet.json(&["ps", "--group", "Lab", "--pinned"], 0);
    assert_eq!(scoped["data"]["jobs"], json!([train]));
    let devices = fleet.json(&["devices", "train"], 0).to_string();
    assert!(!devices.contains("secret") && !devices.contains("hash"));
    fleet.wait_for("eval-1024");
    for full in [false, true] {
        for json in [false, true] {
            let mut cmd = fleet.cli(&[
                "ps",
                "train",
                "--watch",
                "--count",
                "2",
                "--interval",
                "0.01",
                "--wide",
            ]);
            if full {
                cmd.arg("--full-command");
            }
            if json {
                cmd.arg("--json");
            }
            let result = cmd.output().unwrap();
            assert!(result.status.success() && result.stderr.is_empty());
            let text = String::from_utf8(result.stdout).unwrap();
            assert!(!text.contains("hash"));
            assert_eq!(text.matches("secret").count(), if full { 2 } else { 0 });
            if json {
                assert_eq!(text.lines().count(), 2);
                for line in text.lines() {
                    let frame: serde_json::Value = serde_json::from_str(line).unwrap();
                    assert_eq!(frame["data"]["jobs"][0]["program"], "run");
                }
            } else {
                assert_eq!(text.matches("run").count(), 2);
                assert!(text.contains("NVIDIA 0:300") && text.contains("NVIDIA 1:—"));
            }
        }
    }
    let timeout = fleet.json(&["ps", "train", "--fresh", "--timeout", "0.05"], 1);
    assert_eq!(timeout["errors"][0]["code"], "timeout");
    assert!(timeout["data"]["jobs"].is_null());
    assert_eq!(fleet.sessions("train"), 1);
}
