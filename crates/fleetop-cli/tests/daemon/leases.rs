use crate::child::SpawnGuarded;
use crate::support::Fleet;

#[test]
fn visibility_batches_are_atomic_before_monitoring_and_shared_with_the_dashboard() {
    let fleet = Fleet::new();
    fleet.configure("Host train eval", r#"{"names":{"train":"Lab"},"pins":["train"],"notes":{"train":{"text":"keep","updated":1}}}"#);
    let bad = fleet.json(&["hide", "train", "missing", "--bad", "other"], 2);
    assert_eq!(bad["errors"].as_array().unwrap().len(), 3);
    assert_eq!(fleet.json(&["hosts"], 0)["data"][0]["hidden"], false);
    fleet.json(&["hide", "train", "eval"], 0);
    assert_eq!(
        fleet.json(&["daemon", "status"], 0)["data"]["running"],
        false
    );
    assert_eq!(
        fleet.json(&["status"], 0)["data"]["servers"],
        serde_json::json!([])
    );
    assert_eq!(fleet.sessions("train"), 0);
    let mut client = fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
        .unwrap()
        .unwrap();
    let mut feed = client.dashboard();
    assert!(feed.next_frame().unwrap().hosts.is_empty());
    fleet.json(&["unhide", "train"], 0);
    let mut frame = feed.next_frame().unwrap();
    assert_eq!(frame.hosts[0].alias, "train");
    let org = &mut frame.settings.organization;
    assert_eq!(org.display_name("train"), "Lab");
    assert!(org.pinned("train"));
    assert_eq!(org.note("train").unwrap().text, "keep");
    fleet.wait_for("train.sessions");
    org.hidden.insert("train".into());
    client
        .commit(frame.settings_revision, frame.settings)
        .unwrap();
    assert_eq!(fleet.json(&["hosts"], 0)["data"][0]["hidden"], true);
    wait_for_release(&fleet);
    assert_eq!(fleet.sessions("eval"), 0);
}

#[test]
fn hiding_keeps_explicit_watchers_until_the_last_subscription_ends() {
    let fleet = Fleet::new();
    fleet.configure("Host train eval", "{}");
    fleet.sample("train", 1024);
    fleet.sample("eval", 2048);
    fleet.json(&["status"], 0);
    let connect = || {
        fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
            .unwrap()
            .unwrap()
    };
    let mut a = connect();
    let mut b = connect();
    let mut first = a.subscribe(vec!["train".into()]);
    first.next_status().unwrap();
    fleet.json(&["hide", "train"], 0);
    assert_eq!(first.refresh().unwrap().servers.len(), 1);
    let mut second = b.subscribe(vec!["train".into()]);
    assert_eq!(second.next_status().unwrap().servers.len(), 1);
    drop(first);
    assert_eq!(a.dashboard().next_frame().unwrap().hosts.len(), 1);
    let grouped = fleet.json(&["ps", "--group", "Hosts"], 0);
    let jobs = grouped["data"]["jobs"].as_array().unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0]["alias"], "eval");
    assert_eq!(fleet.json(&["status"], 0)["data"]["summary"]["online"], 1);
    assert_eq!(
        fleet.json(&["status", "train"], 0)["data"]["summary"]["online"],
        1
    );
    fleet.sample("train", 4096);
    fleet.wait_for("train-4096");
    assert_eq!(second.refresh().unwrap().servers.len(), 1);
    assert_eq!(fleet.sessions("train"), 1);
    drop(second);
    wait_for_release(&fleet);
    assert_eq!(
        fleet.json(&["hosts", "train"], 0)["data"][0]["hidden"],
        true
    );
    fleet.json(&["status", "train"], 0);
    wait_for_release(&fleet);
    assert_eq!(fleet.sessions("train"), 2);
    assert_eq!(fleet.sessions("eval"), 1);
}

#[test]
fn releasing_a_watch_ends_only_its_subscription_on_a_reused_connection() {
    let fleet = Fleet::new();
    fleet.configure("Host train eval", r#"{"hidden":["train"]}"#);
    fleet.sample("train", 1024);
    fleet.sample("eval", 2048);
    fleet.json(&["status"], 0);
    let mut client = fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
        .unwrap()
        .unwrap();
    let mut watch =
        client
            .subscribe(vec!["train".into()])
            .with_options(fleetop_core::daemon::StatusOptions {
                watch: true,
                ..Default::default()
            });
    assert_eq!(watch.next_status().unwrap().servers[0].alias, "train");
    drop(watch);
    assert_eq!(client.info().unwrap().monitored, 1);
    assert_eq!(client.status(&[]).unwrap().servers[0].alias, "eval");
    assert_eq!(fleet.sessions("eval"), 1);
}

#[test]
fn interrupted_hidden_watch_releases_the_collector_before_the_first_sample() {
    let fleet = Fleet::new();
    fleet.configure("Host train", r#"{"hidden":["train"]}"#);
    let mut watch = fleet
        .cli(&["status", "train", "--watch", "--timeout", "60"])
        .spawn_guarded();
    fleet.wait_for("train.sessions");
    watch.kill().unwrap();
    watch.wait().unwrap();
    wait_for_release(&fleet);
}

fn wait_for_release(fleet: &Fleet) {
    let active = std::fs::File::options()
        .write(true)
        .open(fleet.0.path().join("train.active"))
        .unwrap();
    let start = std::time::Instant::now();
    while active.try_lock().is_err() {
        assert!(
            start.elapsed().as_secs() < 3,
            "hidden collector still alive"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[test]
fn delayed_start_cannot_recreate_a_released_fixture() {
    let fleet = Fleet::new();
    let path = fleet.0.path().to_owned();
    let mut launch = fleet.cli(&["--fleetop-resident", "1"]);
    launch.current_dir(path.parent().unwrap());
    drop(fleet);
    assert!(!launch.status().unwrap().success());
    assert!(!path.exists());
}

#[test]
fn hidden_leases_share_one_retry_budget_until_manual_reconnect() {
    let fleet = Fleet::new();
    fleet.configure("Host offline", r#"{"hidden":["offline"]}"#);
    fleet
        .cli(&["daemon", "start"])
        .env("FLEETOP_TEST_RETRY_MS", "100")
        .output()
        .unwrap();
    for attempt in 1..=3 {
        if attempt > 1 {
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
        let row = fleet.json(&["status", "offline"], 1);
        assert_eq!(row["data"]["servers"][0]["retries_exhausted"], attempt == 3);
    }
    fleet.json(&["status", "offline", "--fresh"], 1);
    fleet.json(&["unhide", "offline"], 0);
    fleet.json(&["status", "offline"], 1);
    assert_eq!(fleet.sessions("offline"), 3);
    fleet.json(&["reconnect", "offline"], 1);
    assert_eq!(fleet.sessions("offline"), 4);
}

#[test]
fn hidden_retry_budget_follows_the_destination_across_leases() {
    use std::fs;

    let fleet = Fleet::new();
    fleet.configure("Include *.conf", r#"{"hidden":["train"]}"#);
    let config = fleet.0.path().join(".ssh/train.conf");
    fs::write(&config, "Host train\nhostname old").unwrap();
    fleet.frame("train", "failure:Connection refused");
    fleet
        .cli(&["daemon", "start"])
        .env("FLEETOP_TEST_RETRY_MS", "0")
        .output()
        .unwrap();
    let mut client = fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
        .unwrap()
        .unwrap();
    let train = ["train".into()];
    assert!(client.status(&train).unwrap().servers[0].retries_exhausted);
    assert_eq!(client.info().unwrap().monitored, 0);

    fleet.sample("train", 2048);
    fs::write(&config, "Host train\nhostname old\n# unchanged").unwrap();
    assert!(client.status(&train).unwrap().servers[0].retries_exhausted);
    assert_eq!(client.info().unwrap().monitored, 0);
    assert_eq!(fleet.sessions("train"), 3);

    fs::write(fleet.0.path().join("train.slow"), "").unwrap();
    fs::write(&config, "Host train\nhostname new").unwrap();
    fleet.json(&["hosts", "train"], 0);
    fleet.json(&["unhide", "train"], 0);
    let rows = client.reconnect_and_wait(train.to_vec()).unwrap();
    assert!(rows[0].outcome == fleetop_core::daemon::Outcome::Connecting);
    assert_eq!(client.status(&train).unwrap().summary.online, 1);
    assert_eq!(fleet.sessions("train"), 4);
    assert!(!fleet.0.path().join("train.overlap").exists());
}
