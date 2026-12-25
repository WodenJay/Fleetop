#[allow(
    dead_code,
    reason = "Each integration test binary uses a subset of the shared fixtures"
)]
mod support;

#[test]
fn isolated_updates_never_contact_the_release_channel() {
    let fleet = support::Fleet::new();
    fleet.configure("", r#"{"updates":"manual"}"#);
    for args in [&["update", "--check"][..], &["update"]] {
        let result = fleet.json(args, 1);
        assert_eq!(result["errors"][0]["code"], "update_failed");
        assert_eq!(
            result["errors"][0]["message"],
            "Updates are disabled in an isolated session."
        );
    }
}

#[test]
fn automatic_cli_updates_default_on_and_are_independent_of_the_desktop() {
    use fleetop_core::daemon::{
        Client, Component,
        update::{Action, UpdateMode},
    };
    let fleet = support::Fleet::new();
    fleet.configure("", r#"{"updates":"manual"}"#);
    fleet.json(&["daemon", "start"], 0);
    let mut desktop = Client::connect_isolated(fleet.0.path()).unwrap().unwrap();
    assert_eq!(
        desktop.update(Component::Cli, Action::Status).unwrap().mode,
        UpdateMode::Automatic
    );
    for (value, mode) in [("off", "manual"), ("on", "automatic")] {
        let result = fleet.json(&["update", "--auto", value], 0);
        assert_eq!(result["data"]["mode"], mode);
        assert_eq!(
            desktop.update(Component::Gui, Action::Status).unwrap().mode,
            UpdateMode::Manual
        );
    }
}

#[cfg(debug_assertions)]
#[test]
fn incompatible_cli_can_update_but_cannot_modify_shared_settings() {
    let fleet = support::Fleet::new();
    fleet.configure("Host lab", "{}");
    let pid = fleet.json(&["daemon", "start"], 0)["data"]["pid"].clone();
    std::fs::write(fleet.0.path().join("incompatible"), "2.0.0").unwrap();
    for (args, expected) in [
        (
            &["rename", "lab", "changed", "--json"][..],
            "Run fleetop update",
        ),
        (&["status", "--json"][..], "Run fleetop update"),
        (
            &["update", "--json"][..],
            "Updates are disabled in an isolated session.",
        ),
    ] {
        let result = fleet
            .cli(args)
            .env("FLEETOP_TEST_OLD_CLIENT", "1")
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(1));
        let report: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert!(
            report["errors"][0]["message"]
                .as_str()
                .unwrap()
                .contains(expected),
            "{report}"
        );
    }
    assert_eq!(fleet.json(&["daemon", "status"], 0)["data"]["pid"], pid);
    assert!(!fleet.json(&["hosts"], 0).to_string().contains("changed"));
}

#[cfg(debug_assertions)]
#[test]
fn invalid_commands_report_local_errors_before_offering_an_update() {
    let fleet = support::Fleet::new();
    fleet.configure("Host lab", "{}");
    fleet.json(&["daemon", "start"], 0);
    std::fs::write(fleet.0.path().join("incompatible"), "2.0.0").unwrap();
    for args in [
        &["note", "set", "lab", "--bad", "--json"][..],
        &["alert", "add", "lab", "--group", "Lab", "--bad", "--json"][..],
    ] {
        let result = fleet
            .cli(args)
            .env("FLEETOP_TEST_OLD_CLIENT", "1")
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(2));
        let report: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(report["errors"].as_array().unwrap().len(), 2, "{report}");
    }
}

#[test]
fn auto_reports_all_invalid_options_without_starting_monitoring() {
    let fleet = support::Fleet::new();
    let result = fleet.json(
        &["update", "--auto", "maybe", "--check", "--auto", "--bad"],
        2,
    );
    let errors = result["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 5, "{errors:?}");
    assert!(
        errors
            .iter()
            .any(|e| e["message"].as_str().unwrap().contains("on or off"))
    );
    assert!(
        fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
            .unwrap()
            .is_none()
    );
}

#[test]
fn update_help_explains_check_without_starting_monitoring() {
    let fleet = support::Fleet::new();
    let result = fleet.cli(&["update", "--help"]).output().unwrap();
    assert!(result.status.success());
    let help = String::from_utf8(result.stdout).unwrap();
    assert!(help.contains("--check") && help.contains("--json"));
    assert!(help.contains("--auto on|off") && help.contains("default: on"));
    assert!(help.contains("CLI and shared daemon") && help.contains("desktop stays open"));
    assert!(help.contains("compatible watches reconnect"));
    assert!(
        fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
            .unwrap()
            .is_none()
    );
}
