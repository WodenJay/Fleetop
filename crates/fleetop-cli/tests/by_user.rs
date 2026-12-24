mod support;
use serde_json::json;
use support::Fleet;

#[test]
fn by_user_counts_shared_devices_and_server_local_processes_in_selected_live_samples() {
    let fleet = Fleet::new();
    // Ignore pat's exact `sleep` command on train.
    fleet.configure("Host train eval offline", r#"{"ignored":{"train":[{
        "user":"pat","program":"sleep",
        "command_hash":[114,13,76,215,134,21,14,107,53,34,21,247,149,168,111,32,229,205,207,59,129,86,9,149,98,177,209,36,228,113,193,176]
    }]}}"#);
    fleet.frame(
        "train",
        "@fleetop:gpu
0,T4,90,500,16000
@fleetop:gpu-status 0
@fleetop:process
gpu 0
job 0 1 300
job 0 2 100
job 0 3 -
job 0 4 30
job 0 5 20
@fleetop:source amd
0,MI250X,80,300,64000,-,die-a
@fleetop:gpu-status 0
@fleetop:process
gpu 0
job 0 1 -
ps 1 lee 1 30
ps 2 lee 1 20
ps 3 sam 2 10
ps 5 pat 1 10
args 5 987 736c65657000
@fleetop:system
users lee sam pat jo
@fleetop:end",
    );
    fleet.sample("eval", 1024);
    let result = fleet.json(&["status", "--by-user"], 3);
    assert_eq!(result["status"], "partial");
    assert_eq!(result["errors"][0]["alias"], "offline");
    let data = &result["data"];
    assert_eq!(data["summary"]["vendors"]["nvidia"]["total"], 3);
    assert_eq!(data["summary"]["vendors"]["amd"]["mine"], 1);
    assert_eq!(
        data["users"],
        json!({
            "lee": {"servers":2,"devices":3,"processes":3,"memory_mib":500,"memory_complete":false},
            "sam": {"servers":1,"devices":1,"processes":1,"memory_mib":null,"memory_complete":false}
        })
    );
    let eval = fleet.json(&["status", "eval", "--by-user"], 0);
    assert_eq!(
        eval["data"]["users"],
        json!({
            "lee": {"servers":1,"devices":1,"processes":1,"memory_mib":100,"memory_complete":true}
        })
    );
    assert!(
        fleet.json(&["status", "eval"], 0)["data"]
            .get("users")
            .is_none()
    );
    assert_eq!(fleet.sessions("eval"), 1);
    fleet.wait_for("eval-1024");
}

#[test]
fn status_only_option_labels_partial_and_unknown_memory_in_the_terminal() {
    let fleet = Fleet::new();
    let help = fleet.cli(&["status", "--help"]).output().unwrap();
    assert!(
        String::from_utf8(help.stdout)
            .unwrap()
            .contains("--by-user")
    );
    fleet.json(&["hosts", "--by-user"], 2);
    fleet.configure("Host train", "{}");
    fleet.frame(
        "train",
        "@fleetop:gpu
0,T4,90,500,16000
1,T4,90,100,16000
@fleetop:gpu-status 0
@fleetop:process
gpu 0
gpu 1
job 0 1 300
job 0 2 -
job 1 3 200
ps 1 lee 1 30
ps 2 lee 1 20
ps 3 sam 2 10
@fleetop:end",
    );
    let output = fleet.cli(&["status", "--by-user"]).output().unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(text.contains("User Servers Devices Processes Memory MiB"));
    assert!(text.contains("lee 1 1 2 300 partial"));
    assert!(text.contains("sam 1 1 1 —"));
}
