#[path = "../support/child.rs"]
mod child;
#[path = "../support/mod.rs"]
mod support;

mod alerts;
mod dashboard;
mod leases;
mod queries;
mod startup;
mod stats;

use support::Fleet;

impl Fleet {
    fn set_monitoring(&self, mode: fleetop_core::daemon::Monitoring) {
        let mut client = self.client();
        let mut frame = client.dashboard().next_frame().unwrap();
        frame.settings.monitoring = Some(mode);
        client
            .commit(frame.settings_revision, frame.settings)
            .unwrap();
    }
}

#[test]
fn interrupted_test_runner_releases_its_resident_and_home() {
    const NAME: &str = "interrupted_test_runner_releases_its_resident_and_home";
    if std::env::var_os("FLEETOP_TEST_ABRUPT_EXIT").is_some()
        && std::env::args().skip(1).eq(["--exact", NAME])
    {
        let fleet = Fleet::new();
        fleet.configure("Host train", "{}");
        fleet.sample("train", 1024);
        fleet.json(&["status"], 0);
        std::process::exit(0);
    }

    let owner = support::Home::new();
    let run = tempfile::tempdir_in(owner.path()).unwrap();
    let status = support::command(std::env::current_exe().unwrap())
        .args(["--exact", NAME])
        .env("FLEETOP_TEST_ABRUPT_EXIT", "1")
        .env("TMPDIR", run.path())
        .env("TMP", run.path())
        .env("TEMP", run.path())
        .status()
        .unwrap();
    assert!(status.success());
    let start = std::time::Instant::now();
    while std::fs::read_dir(run.path()).unwrap().next().is_some() {
        assert!(
            start.elapsed().as_secs() < 5,
            "interrupted test left a fixture"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}
