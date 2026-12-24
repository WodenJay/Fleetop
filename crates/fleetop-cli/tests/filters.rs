mod support;
use serde_json::json;
use support::Fleet;

const MIXED: &str = "@fleetop:gpu
0,A100,0,0,81920
1,H100,0,0,81920
2,A100,5,300,81920
@fleetop:gpu-status 0
@fleetop:process
gpu 0
gpu 1
gpu 2
job 2 1 100
job 2 2 200
ps 1 lee 1 30
ps 2 pat 1 40
args 2 100 72756e0073656372657400
@fleetop:end";

#[test]
fn vendor_and_state_intersect_search_and_scope_share_output() {
    let fleet = Fleet::new();
    fleet.configure("Host mixed", "{}");
    fleet.frame("mixed", &MIXED.replace("@fleetop:end", "@fleetop:source tpu\n0,v5,-,-,-\n@fleetop:gpu-status 0\n@fleetop:process\ngpu 0\n@fleetop:end"));
    let result = fleet.json(
        &[
            "devices", "--search", "nvidia 2", "--vendor", "nvidia", "--state", "taken",
        ],
        0,
    );
    let rows = result["data"]["devices"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], "2");
    fleet.json(
        &[
            "devices",
            "--vendor",
            "tpu",
            "--state",
            "taken",
            "--require-match",
        ],
        5,
    );
    fleet.json(&["ps", "--vendor", "tpu", "--require-match"], 5);
    fleet.json(&["status", "--vendor", "amd", "--require-match"], 5);
    let text = fleet
        .cli(&["free", "--vendor", "nvidia", "--model", "A100", "--share"])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8(text.stdout).unwrap().trim(),
        "Available accelerators: mixed: NVIDIA 0"
    );
    let bad = fleet.json(
        &[
            "devices", "missing", "--vendor", "intel", "--state", "busy", "--mine", "--user",
            "pat", "--search", "", "--group", "absent",
        ],
        2,
    );
    assert_eq!(bad["errors"].as_array().unwrap().len(), 7);
}

#[test]
fn mine_follows_each_login_without_hiding_co_users() {
    let fleet = Fleet::new();
    fleet.configure("Host lab pat-login", "{}");
    for alias in ["lab", "pat-login"] {
        fleet.frame(alias, MIXED);
    }
    let jobs = &fleet.json(&["ps", "--mine"], 0)["data"]["jobs"];
    assert_eq!(jobs.as_array().unwrap().len(), 2);
    for job in jobs.as_array().unwrap() {
        assert_eq!(
            job["user"],
            if job["alias"] == "lab" { "lee" } else { "pat" }
        );
    }
    let devices = fleet.json(&["devices", "--mine"], 0);
    let rows = devices["data"]["devices"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .all(|d| d["users"].as_object().unwrap().len() == 2)
    );
    let status = fleet.json(
        &["status", "--user", "pat", "--search", "H100", "--by-user"],
        0,
    );
    fleet.json(
        &[
            "devices",
            "--user",
            "pat",
            "--search",
            "H100",
            "--require-match",
        ],
        5,
    );
    assert_eq!(status["data"]["summary"]["vendors"]["nvidia"]["total"], 6);
    assert_eq!(status["data"]["users"]["lee"]["servers"], 2);
    fleet.json(&["ps", "--user", "Pat", "--require-match"], 5);
    fleet.json(&["devices", "--mine", "--user", "lee"], 2);
}

#[test]
fn model_is_device_only_while_search_keeps_the_matching_row() {
    let fleet = Fleet::new();
    fleet.configure("Host H100-lab spare", "{}");
    fleet.frame("H100-lab", MIXED);
    fleet.sample("spare", 1024);
    fleet.json(&["status"], 0);
    fleet.wait_for("spare-1024");
    let rows = |args: &[&str]| {
        fleet.json(args, 0)["data"]["devices"]
            .as_array()
            .unwrap()
            .clone()
    };
    assert_eq!(rows(&["devices", "H100-lab", "--search", "h100"]).len(), 3);
    let h100 = rows(&["devices", "H100-lab", "--model", "h10"]);
    assert_eq!(h100.len(), 1);
    assert_eq!(h100[0]["id"], "1");
    let output = fleet
        .cli(&["free", "H100-lab", "--model", "h100", "--share"])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8(output.stdout).unwrap().trim(),
        "Available GPU: H100-lab: GPU1"
    );
    let shared = rows(&["devices", "--search", "SECRET"]);
    assert_eq!(shared.len(), 1);
    assert_eq!(shared[0]["users"]["pat"]["memory_mib"], 200);
    assert!(!shared[0].to_string().contains("secret"));
    let data = &fleet.json(
        &["status", "--search", "SECRET", "--by-group", "--by-user"],
        0,
    )["data"];
    assert_eq!(data["summary"]["online"], 1);
    assert_eq!(data["groups"]["Hosts"]["vendors"]["nvidia"]["total"], 3);
    assert_eq!(data["users"]["lee"]["servers"], 1);
    assert_eq!(data["servers"][0]["devices"].as_array().unwrap().len(), 3);
    assert_eq!(
        fleet.json(&["status", "--search", "you", "--require-match"], 5)["data"]["servers"],
        json!([])
    );
    assert_eq!(fleet.sessions("H100-lab"), 1);
}
