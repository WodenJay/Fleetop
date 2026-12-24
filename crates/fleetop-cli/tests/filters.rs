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
fn model_is_device_only_while_search_keeps_the_matching_row() {
    let fleet = Fleet::new();
    fleet.configure("Host H100-lab spare", "{}");
    fleet.frame("H100-lab", MIXED);
    fleet.sample("spare", 1024);
    fleet.json(&["status"], 0);
    fleet.wait_for("spare-1024");
    let rows = |args: &[&str]| fleet.json(args, 0)["data"]["devices"].as_array().unwrap().clone();
    assert_eq!(rows(&["devices", "H100-lab", "--search", "h100"]).len(), 3);
    let h100 = rows(&["devices", "H100-lab", "--model", "h10"]);
    assert_eq!(h100.len(), 1);
    assert_eq!(h100[0]["id"], "1");
    let output = fleet.cli(&["free", "H100-lab", "--model", "h100", "--share"]).output().unwrap();
    assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), "Available GPU: H100-lab: GPU1");
    let shared = rows(&["devices", "--search", "SECRET"]);
    assert_eq!(shared.len(), 1);
    assert_eq!(shared[0]["users"]["pat"]["memory_mib"], 200);
    assert!(!shared[0].to_string().contains("secret"));
    let data = &fleet.json(&["status", "--search", "SECRET", "--by-group", "--by-user"], 0)["data"];
    assert_eq!(data["summary"]["online"], 1);
    assert_eq!(data["groups"]["Hosts"]["vendors"]["nvidia"]["total"], 3);
    assert_eq!(data["users"]["lee"]["servers"], 1);
    assert_eq!(data["servers"][0]["devices"].as_array().unwrap().len(), 3);
    assert_eq!(fleet.json(&["status", "--search", "you", "--require-match"], 5)["data"]["servers"], json!([]));
    assert_eq!(fleet.sessions("H100-lab"), 1);
}
