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
    let all = fleet.json(&["ps", "--all", "--sort", "runtime"], 0);
    let jobs = all["data"]["jobs"].as_array().unwrap();
    assert_eq!(jobs.len(), 3);
    assert_eq!(jobs[0]["ignored"], true);
    assert_eq!(jobs[0]["memory_mib"], 30);
    assert_eq!(jobs[1]["ignored"], false);
    let rules = fleet.json(&["ps", "--ignored"], 0);
    let rule = &rules["data"]["rules"][0];
    assert_eq!(rule["status"], "running");
    assert_eq!(rule["program"], "sleep");
    assert!(rule["id"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(!rules.to_string().contains("hash"));
    fleet.json(&["ps", "--all", "--ignored"], 2);
    let invalid = fleet.json(&["ps", "--sort", "invalid", "--count", "0"], 2);
    assert!(invalid["errors"].as_array().unwrap().len() >= 2);
}

#[test]
fn confirming_an_old_selection_cannot_ignore_a_reused_pid() {
    use fleetop_core::daemon::{Client, Jobs, StatusOptions};
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    let frame = |args| {
        fleet.frame("train", &format!("@fleetop:gpu\n0,T4,0,80,16000\n@fleetop:gpu-status 0\n@fleetop:process\ngpu 0\njob 0 7 50\nps 7 lee 1 30\nargs 7 1 {args}\n@fleetop:end"))
    };
    frame("78006100");
    fleet.json(&["ps"], 0);
    let mut client = Client::connect_isolated(fleet.0.path()).unwrap().unwrap();
    let mut feed = client
        .subscribe(vec!["train".into()])
        .with_options(StatusOptions {
            jobs: Jobs::List {
                all: false,
                full_command: false,
            },
            watch: true,
            ..Default::default()
        });
    let old = feed
        .next_status()
        .unwrap()
        .ignore_target("train", 7)
        .unwrap();
    frame("78006200");
    let new = feed
        .next_status()
        .unwrap()
        .ignore_target("train", 7)
        .unwrap();
    drop(feed);
    assert!(client.ignore_selected(old).is_err());
    assert_eq!(
        fleet.json(&["ps", "--ignored"], 0)["data"]["rules"],
        json!([])
    );
    client.ignore_selected(new).unwrap();
    assert_eq!(fleet.json(&["ps"], 0)["data"]["jobs"], json!([]));
}

#[test]
fn exact_rules_reclassify_all_instances_and_outlive_the_pid() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    let gpu = "@fleetop:gpu\n0,T4,0,80,16000\n@fleetop:gpu-status 0\n@fleetop:process";
    let jobs = "job 0 7 50\njob 0 8 30\nps 7 lee 1 30\nps 8 lee 2 40\nargs 7 1 780073656372657400\nargs 8 2 780073656372657400";
    fleet.frame("train", &format!("{gpu}\ngpu 0\n{jobs}\n@fleetop:end"));
    let edit = fleet.json(&["ignore", "train", "7"], 0);
    assert!(!edit.to_string().contains("secret"));
    assert_eq!(fleet.json(&["ps"], 0)["data"]["jobs"], json!([]));
    let status = fleet.json(&["status", "--by-user"], 0);
    let counts = &status["data"]["summary"]["vendors"]["nvidia"];
    assert_eq!(counts["mine"], 0);
    assert_eq!(counts["free"], 1);
    let all = fleet.json(&["ps", "--all", "--search", "secret", "--mine"], 0);
    assert_eq!(all["data"]["jobs"].as_array().unwrap().len(), 2);
    assert!(!all.to_string().contains("secret"));
    let rules = fleet.json(&["ps", "--ignored", "--wide", "--search", "SECRET"], 0);
    assert!(!rules.to_string().contains("secret"));
    let id = rules["data"]["rules"][0]["id"].as_str().unwrap();
    let unknown = fleet.json(
        &[
            "ps",
            "--ignored",
            "--full-command",
            "--fresh",
            "--timeout",
            "0.05",
        ],
        3,
    );
    assert_eq!(unknown["data"]["rules"][0]["status"], "unknown");
    assert!(!unknown.to_string().contains("secret"));
    let full = fleet.json(&["ps", "--ignored", "--full-command"], 0);
    assert_eq!(full["data"]["rules"][0]["status"], "running");
    assert_eq!(full["data"]["rules"][0]["command"], "x secret");
    let mut viewer = fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
        .unwrap()
        .unwrap();
    let mut feed = viewer.dashboard();
    let first = feed.next_frame().unwrap();
    assert_eq!(first.hosts[0].ignored_processes.len(), 2);
    assert_eq!(first.hosts[0].gpus[0].memory.used_mib, Some(80));
    fleet.json(&["unignore", "train", id], 0);
    let restored = feed.next_frame().unwrap();
    assert!(restored.hosts[0].gpus[0].used_by("lee"));
    assert_eq!(restored.hosts[0].last_seen, first.hosts[0].last_seen);
    fleet.json(&["ignore", "train", "8"], 0);
    feed.next_frame().unwrap();
    for (util, evidence, expected) in [(1, "gpu 0", "taken"), (0, "", "unknown")] {
        let header = gpu.replace("T4,0", &format!("T4,{util}"));
        fleet.frame(
            "train",
            &format!("{header}\n{evidence}\n{jobs}\n@fleetop:end"),
        );
        let frame = feed.next_frame().unwrap();
        let device = &frame.hosts[0].gpus[0];
        assert_eq!(json!(device.occupancy()), expected);
        assert_eq!(device.memory.used_mib, Some(80));
    }
    for (processes, state) in [("gpu 0\njob 0 9 20", "unknown"), ("gpu 0", "not_running")] {
        fleet.frame("train", &format!("{gpu}\n{processes}\n@fleetop:end"));
        feed.next_frame().unwrap();
        let rules = fleet.json(&["ps", "--ignored", "--full-command"], 0);
        let rule = &rules["data"]["rules"][0];
        assert_eq!(rule["status"], state);
        assert!(rule.get("command").is_none());
        if state == "not_running" {
            fleet.json(&["unignore", "train", rule["id"].as_str().unwrap()], 0);
        } else {
            fleet.json(&["ignore", "train", "9"], 1);
        }
    }
    fleet.json(&["ps", "--ignored", "--require-match"], 5);
}

#[test]
fn uncertain_identity_or_command_cannot_create_an_exception() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.frame("train", "@fleetop:gpu\n0,T4,0,80,16000\n@fleetop:gpu-status 0\n@fleetop:process\ngpu 0\njob 0 1 20\njob 0 2 20\njob 0 3 20\njob 0 4 20\nps 1 lee 0 30\nargs 2 1 7800\nps 3 lee 0 30\nps 3 sam 0 30\nargs 3 1 7800\nps 4 lee 0 30\nargs 4 1 7800\nargs 4 2 7900\n@fleetop:end");
    for pid in ["1", "2", "3", "4"] {
        fleet.json(&["ignore", "train", pid], 1);
    }
    assert_eq!(
        fleet.json(&["ps", "--ignored"], 0)["data"]["rules"],
        json!([])
    );
}

#[test]
fn hidden_rules_survive_restart_and_can_be_removed_offline() {
    let fleet = Fleet::new();
    fleet.configure("Host train", r#"{"hidden":["train"]}"#);
    fleet.frame("train", "@fleetop:gpu\n0,T4,0,80,16000\n@fleetop:gpu-status 0\n@fleetop:process\ngpu 0\njob 0 42 80\nps 42 lee 0 30\nargs 42 1 7800\n@fleetop:end");
    fleet.json(&["ignore", "train", "42"], 0);
    let rules = fleet.json(&["ps", "train", "--ignored"], 0);
    let id = rules["data"]["rules"][0]["id"].as_str().unwrap();
    fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
        .unwrap()
        .unwrap()
        .shutdown()
        .unwrap();
    fleet.json(&["unignore", "train", id], 0);
    assert!(
        fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
            .unwrap()
            .is_none()
    );
    assert_eq!(
        fleet.json(&["ps", "train"], 0)["data"]["jobs"][0]["pid"],
        42
    );
}

#[test]
fn requested_process_evidence_distinguishes_partial_empty_and_unavailable() {
    let fleet = Fleet::new();
    fleet.configure("Host mixed empty denied limited incomplete", "{}");
    let gpu = "@fleetop:gpu\n0,T4,0,100,16000\n@fleetop:gpu-status 0\n@fleetop:process";
    let denied = "query-failed denied 0";
    fleet.frame("denied", &format!("{gpu}\n{denied}\n@fleetop:end"));
    fleet.frame("empty", &format!("{gpu}\ngpu 0\n@fleetop:end"));
    fleet.frame("limited", &format!("{gpu}\njob 0 4 80\n@fleetop:end"));
    fleet.frame("mixed", &format!("{gpu}\ngpu 0\njob 0 4 80\n@fleetop:source amd\n0,MI250X,0,300,64000,-,die-a\n@fleetop:gpu-status 0\n@fleetop:process\n{denied}\n@fleetop:end"));
    fleet.frame("incomplete", &format!("{gpu}\ngpu 0\njob 0 4 80\n@fleetop:source amd\n0,MI250X,0,300,64000,-,die-a\n@fleetop:gpu-status 0\n@fleetop:process\n@fleetop:end"));
    let scoped = fleet.json(&["ps", "incomplete", "--vendor", "amd"], 1);
    assert!(scoped["data"]["jobs"].is_null());
    assert_eq!(scoped["data"]["servers"][0]["processes"], "unavailable");
    let partial = fleet.json(&["ps", "mixed"], 3);
    assert_eq!(partial["errors"][0]["vendor"], "amd");
    assert_eq!(partial["data"]["jobs"][0]["memory_mib"], 80);
    assert_eq!(partial["data"]["servers"][0]["processes"], "partial");
    fleet.json(&["ps", "mixed", "--vendor", "nvidia"], 0);
    let denied_vendor = fleet.json(&["ps", "mixed", "--vendor", "amd"], 1);
    assert!(denied_vendor["data"]["jobs"].is_null());
    fleet.json(&["devices", "mixed", "--vendor", "nvidia"], 0);
    fleet.json(&["free", "mixed", "--vendor", "nvidia"], 0);
    let failed = fleet.json(&["ps", "denied", "--require-match"], 1);
    assert_eq!(failed["errors"][0]["alias"], "denied");
    assert!(failed["data"]["jobs"].is_null());
    let limited = fleet.json(&["ps", "limited"], 3);
    assert_eq!(limited["data"]["jobs"][0]["pid"], 4);
    let empty = fleet.json(&["ps", "empty", "--require-match"], 5);
    assert_eq!(empty["data"]["jobs"], json!([]));
    fleet.json(&["ps", "empty", "denied"], 3);
    for (alias, code, expected) in [
        ("empty", 5, "success"),
        ("denied", 1, "error"),
        ("mixed", 3, "partial"),
    ] {
        let watched = fleet.json(
            &["ps", alias, "--watch", "--count", "1", "--require-match"],
            code,
        );
        assert_eq!(watched["status"], expected);
        assert_eq!(watched["data"]["jobs"].is_null(), alias == "denied");
    }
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
