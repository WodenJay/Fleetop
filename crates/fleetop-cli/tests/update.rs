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
fn update_help_explains_check_without_starting_monitoring() {
    let fleet = support::Fleet::new();
    let result = fleet.cli(&["update", "--help"]).output().unwrap();
    assert!(result.status.success());
    let help = String::from_utf8(result.stdout).unwrap();
    assert!(help.contains("--check") && help.contains("--json"));
    assert!(help.contains("reopens") && help.contains("watches reconnect"));
    assert!(
        fleetop_core::daemon::Client::connect_isolated(fleet.0.path())
            .unwrap()
            .is_none()
    );
}
