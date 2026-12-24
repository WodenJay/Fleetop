#[allow(dead_code)]
mod support;
use serde_json::Value;
use std::{env, fs};
use support::Fleet;

fn install(bin: &std::path::Path) -> std::path::PathBuf {
    let executable = bin.join(format!("fleetop{}", env::consts::EXE_SUFFIX));
    if let Some(archive) = env::var_os("FLEETOP_TEST_CLI") {
        #[cfg(windows)]
        let result = support::command("python")
            .args(["-m", "zipfile", "-e"])
            .arg(archive)
            .arg(bin)
            .status();
        #[cfg(unix)]
        let result = support::command("tar")
            .arg("-xzf")
            .arg(archive)
            .arg("-C")
            .arg(bin)
            .status();
        assert!(result.unwrap().success());
    } else {
        fs::copy(env!("CARGO_BIN_EXE_fleetop"), &executable).unwrap();
    }
    assert_eq!(fs::read_dir(bin).unwrap().count(), 1);
    executable
}

#[test]
fn standalone_cli_monitors_without_a_display_or_desktop() {
    let bin = tempfile::tempdir().unwrap();
    let fleet = Fleet(tempfile::tempdir().unwrap(), install(bin.path()));
    fleet.configure("Host train eval", "{}");
    fleet.sample("train", 1024);
    fleet.frame("eval", "failure:Permission denied (publickey).");
    let help = fleet.cli(&["--help"]).output().unwrap();
    assert!(help.status.success() && String::from_utf8_lossy(&help.stdout).contains("Usage:"));
    let version = fleet.cli(&["--version"]).output().unwrap();
    assert!(version.status.success());
    assert_eq!(
        String::from_utf8_lossy(&version.stdout).trim(),
        concat!("fleetop ", env!("CARGO_PKG_VERSION"))
    );
    assert_eq!(fleet.json(&["hosts"], 0)["data"][0]["alias"], "train");
    let resident = || fleet.json(&["daemon", "status"], 0)["data"].clone();
    assert_eq!(resident()["running"], false);
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                let status = fleet.json(&["status"], 3);
                assert_eq!(status["data"]["summary"]["online"], 1);
                assert_eq!(status["errors"][0]["alias"], "eval");
            });
        }
    });
    let pid = resident()["pid"].as_u64().unwrap();
    let error = fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
        .unwrap()
        .unwrap()
        .show_gui()
        .unwrap_err();
    assert!(error.to_string().contains("not installed"), "{error}");
    fleet.sample("train", 2048);
    fleet.wait_for("train-2048");
    fleet.sample("eval", 4096);
    fleet.json(&["reconnect", "eval"], 0);
    let watch = fleet
        .cli(&[
            "status",
            "--watch",
            "--interval",
            "0.1",
            "--count",
            "2",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(watch.status.success(), "{watch:?}");
    let frames: Vec<Value> = String::from_utf8(watch.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(frames.len(), 2);
    for frame in frames {
        assert_eq!(frame["data"]["summary"]["online"], 2);
        assert_eq!(frame["data"]["servers"][0]["memory"]["total_mib"], 2048);
    }
    assert_eq!(resident()["pid"], pid);
    assert_eq!(fleet.sessions("train"), 1);
    assert_eq!(fleet.sessions("eval"), 2);
    fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
        .unwrap()
        .unwrap()
        .shutdown()
        .unwrap();
    assert_eq!(resident()["running"], false);
}
