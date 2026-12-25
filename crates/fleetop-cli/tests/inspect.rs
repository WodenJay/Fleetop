mod support;
use serde_json::json;
use support::Fleet;

const FRAME: &str = "@fleetop:gpu
0,T4,25,500,1000,-,GPU-a
@fleetop:gpu-status 0
@fleetop:process
gpu 0
job 0 7 300
ps 7 lee 2 40
args 7 1 780073656372657400
@fleetop:source amd
@fleetop:gpu-status 1
@fleetop:system
cpu 1 0 0 1 0 0 0 0
cores 8
load 1.5
uptime 40
users lee sam
MemTotal: 4096
MemAvailable: 1024
@fleetop:end";

#[test]
fn cpu_subscriptions_share_the_collector_but_only_inspection_gets_processes() {
    use fleetop_core::daemon::{Client, StatusOptions};
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    let frame = |t| {
        fleet.frame("train", &format!("@fleetop:gpu\n@fleetop:system\nclock 100 {t}\ncpu {t} 0 0 {t} 0 0 0 0\ncpu0 {t} 0 0 {t} 0 0 0 0\ntask 7 lee 1 {t}00 0 compile\n@fleetop:end"))
    };
    frame(10);
    fleet.json(&["status"], 0);
    let mut client = Client::connect_isolated(fleet.0.path()).unwrap().unwrap();
    let mut cards = client
        .subscribe(vec!["train".into()])
        .with_options(StatusOptions {
            cpu: true,
            watch: true,
            ..Default::default()
        });
    cards.next_status().unwrap();
    frame(11);
    let status = cards.next_status().unwrap();
    let cpu = status.servers[0].cpu.as_ref().unwrap();
    assert_eq!(cpu.top, [("lee".into(), 1.)]);
    assert_eq!(cpu.logical[0].percent, Some(50));
    assert_eq!(cpu.trend.last(), Some(&Some(50.)));
    assert!(cpu.processes.is_none());
    drop(cards);
    for (text, expected) in [("compile", 1), ("H100", 0)] {
        let mut search = client
            .subscribe(vec!["train".into()])
            .with_options(StatusOptions {
                cpu: true,
                cpu_search: Some(text.into()),
                ..Default::default()
            });
        assert_eq!(search.next_status().unwrap().servers.len(), expected);
    }
    let mut detail = client
        .subscribe(vec!["train".into()])
        .with_options(StatusOptions {
            cpu: true,
            inspect: true,
            ..Default::default()
        });
    let status = detail.next_status().unwrap();
    let process = &status.servers[0]
        .cpu
        .as_ref()
        .unwrap()
        .processes
        .as_ref()
        .unwrap()[0];
    assert_eq!(process.program, "compile");
    assert_eq!(process.percent, Some(100.));
    assert_eq!(fleet.sessions("train"), 1);
}

#[test]
fn inspect_keeps_system_and_visible_jobs_when_one_vendor_fails() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.frame("train", FRAME);
    let first = fleet.json(&["inspect", "train", "--wide"], 3);
    assert_eq!(first["command"], "inspect");
    assert_eq!(first["errors"][0]["vendor"], "amd");
    let data = &first["data"];
    assert_eq!(data["cores"], 8);
    assert_eq!(data["load"], 1.5);
    assert_eq!(data["memory"]["used_mib"], 3);
    assert_eq!(data["uptime_seconds"], 40);
    assert_eq!(data["logged_in"], json!(["lee", "sam"]));
    assert_eq!(data["devices"][0]["unattributed_mib"], 200);
    assert_eq!(data["jobs"][0]["program"], "x");
    assert_eq!(data["processes"], "partial");
    assert!(data.get("history").is_none());
    for private in ["secret", "hash", "start_ticks"] {
        assert!(!first.to_string().contains(private));
    }
    let note = fleet.json(&["note", "set", "train", "Busy"], 0);
    let next = fleet.json(&["inspect", "train", "--full-command"], 3);
    assert_eq!(next["data"]["jobs"][0]["command"], "x secret");
    assert_eq!(next["data"]["note"], "Busy");
    assert_eq!(next["data"]["note_updated_at"], note["data"]["updated_at"]);
    fleet.json(&["ignore", "train", "7"], 0);
    let ignored = fleet.json(&["inspect", "train", "--full-command"], 3);
    assert_eq!(ignored["data"]["jobs"], json!([]));
    assert_eq!(ignored["data"]["devices"][0]["ignored_process_count"], 1);
    assert!(!ignored.to_string().contains("secret"));
    assert_eq!(fleet.sessions("train"), 1);
}

#[test]
fn history_follows_physical_devices_across_gaps_and_disconnects() {
    let fleet = Fleet::new();
    fleet.configure("Host train offline", r#"{"hidden":["offline"]}"#);
    fleet.frame("train", FRAME);
    let args = ["inspect", "train", "--history"];
    let first = fleet.json(&args, 3);
    let start = &first["data"]["history"]["cpu_percent"][0]["timestamp"];
    assert_eq!(*start, first["data"]["last_sample_at"]);
    let mut client = fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
        .unwrap()
        .unwrap();
    let mut feed = client.dashboard();
    feed.next_frame().unwrap();
    fleet.sample("train", 20);
    fleet.wait_for("train-20");
    feed.next_frame().unwrap();
    let gap = fleet.json(&args, 0);
    assert!(
        gap["data"]["history"]["devices"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["physical"] == "GPU-a" && d["id"].is_null())
    );
    fleet.frame(
        "train",
        &FRAME
            .replace("0,T4,25,500", "0,T4,5,10,1000,-,GPU-b\n1,T4,75,250")
            .replace("gpu 0\njob 0", "gpu 0\ngpu 1\njob 1"),
    );
    feed.next_frame().unwrap();
    let latest = fleet.json(&args, 3);
    let history = &latest["data"]["history"];
    let gpu = history["devices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["physical"] == "GPU-a")
        .unwrap();
    assert_eq!(gpu["id"], "1");
    let points = &gpu["utilization_percent"];
    assert_eq!(points[0]["timestamp"], *start);
    assert_eq!(points[0]["value"], 25.0);
    assert!(gpu["memory_percent"][1]["value"].is_null());
    assert_eq!(gpu["memory_percent"][2]["value"], 25.0);
    assert_eq!(points[2]["value"], 75.0);
    assert_ne!(points[1]["timestamp"], points[2]["timestamp"]);
    fleet.frame("train", "disconnect");
    feed.next_frame().unwrap();
    let stale = fleet.json(&["inspect", "train", "--history", "--full-command"], 1);
    assert_eq!(stale["data"]["stale"], true);
    assert_eq!(
        stale["data"]["last_sample_at"],
        latest["data"]["last_sample_at"]
    );
    assert!(stale["data"]["cores"].is_null());
    assert!(stale["data"]["jobs"].is_null());
    assert_eq!(stale["data"]["processes"], "unavailable");
    assert!(!stale.to_string().contains("secret"));
    let never = fleet.json(&["inspect", "offline", "--history"], 1);
    assert_eq!(never["data"]["stale"], false);
    assert!(never["data"]["last_sample_at"].is_null());
    assert_eq!(never["data"]["history"]["cpu_percent"], json!([]));
}

#[test]
fn terminal_watch_shows_sections_and_trends_without_arguments() {
    let fleet = Fleet::new();
    fleet.configure("Host train", "{}");
    fleet.frame("train", FRAME);
    let result = fleet
        .cli(&[
            "inspect",
            "train",
            "--wide",
            "--history",
            "--watch",
            "--count",
            "2",
            "--interval",
            "0.05",
        ])
        .output()
        .unwrap();
    let text = String::from_utf8(result.stdout).unwrap();
    assert_eq!(text.matches("System").count(), 2, "{text}");
    for label in [
        "Accelerators",
        "Processes",
        "Logged in",
        "lee",
        "Unattributed",
        "Note",
        "History",
        "GPU-a",
        "Program",
    ] {
        assert!(text.contains(label), "{text}");
    }
    assert!(!text.contains("secret"));
    let fresh = fleet.json(
        &[
            "inspect",
            "train",
            "--fresh",
            "--timeout",
            "0.05",
            "--full-command",
        ],
        1,
    );
    assert_eq!(fresh["errors"][0]["code"], "timeout");
    assert!(fresh["data"]["logged_in"].is_null());
    assert!(!fresh.to_string().contains("secret"));
}

#[test]
fn inspect_requires_one_explicit_alias() {
    let fleet = Fleet::new();
    fleet.configure("Host train eval", "{}");
    for args in [&["inspect"][..], &["inspect", "train", "eval"]] {
        let response = fleet.json(args, 2);
        assert!(
            response["errors"][0]["message"]
                .as_str()
                .unwrap()
                .contains("exactly one")
        );
    }
    fleet.json(&["inspect", "train", "--pinned"], 2);
}
