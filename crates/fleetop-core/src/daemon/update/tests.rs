use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

#[derive(Default)]
struct Fixture {
    gate: Option<std::sync::Barrier>,
    full_only: bool,
    corrupted: bool,
    rolled_back: bool,
    checks: AtomicUsize,
    downloads: AtomicUsize,
}

impl Source for Fixture {
    fn attempted(&self, _: Component, _: &str) -> bool {
        self.rolled_back
    }
    fn automatic(&self) -> bool {
        true
    }
    fn latest(&self, _: Component) -> anyhow::Result<Option<release::Release>> {
        if self.checks.fetch_add(1, Ordering::SeqCst) == 0
            && let Some(gate) = &self.gate
        {
            gate.wait();
        }
        Ok(Some(serde_json::from_str(
            r#"{"tag_name":"v99.0.0","body":"Fixes","draft":false,"prerelease":false}"#,
        )?))
    }
    fn download(
        &self,
        component: Component,
        tag: &str,
        progress: &dyn Fn(u64, Option<u64>),
    ) -> anyhow::Result<release::Verified> {
        self.downloads.fetch_add(1, Ordering::SeqCst);
        release::fixture(component, tag, self.full_only, self.corrupted, progress)
    }
}

fn desktop(source: Arc<Fixture>, mode: UpdateMode) -> Arc<Target> {
    let updates = Updates::new(source);
    updates.gui.configure(mode);
    updates.gui.clone()
}

fn finished(updates: &Arc<Target>) -> Status {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let status = updates.request(Action::Status);
        if !status.busy() {
            return status;
        }
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
}

#[test]
fn missing_cli_or_corrupted_download_never_reaches_handoff() {
    for full_only in [true, false] {
        let source = Arc::new(Fixture {
            full_only,
            corrupted: !full_only,
            ..Default::default()
        });
        let updates = Updates::new(source).cli.clone();
        updates.request(Action::Stage);
        let status = finished(&updates);
        assert_eq!(status.phase, Phase::Failed);
        assert_eq!(
            status.error.as_deref(),
            Some("Could not verify the update. Nothing was installed.")
        );
        assert!(status.package.is_none());
        assert!(updates.state.lock().unwrap().handoff(false).is_none());
    }
}

#[test]
fn simultaneous_clients_share_one_check_and_one_verified_package() {
    let source = Arc::new(Fixture {
        gate: Some(std::sync::Barrier::new(2)),
        ..Default::default()
    });
    let updates = desktop(source.clone(), UpdateMode::Manual);
    updates.request(Action::Check);
    updates.request(Action::Stage);
    updates.request(Action::Stage);
    source.gate.as_ref().unwrap().wait();
    let status = finished(&updates);
    assert_eq!(status.phase, Phase::Staged);
    assert_eq!(status.received, 3);
    assert_eq!(updates.request(Action::Stage), status);
    assert_eq!(source.checks.load(Ordering::SeqCst), 1);
    assert_eq!(source.downloads.load(Ordering::SeqCst), 1);
}

#[test]
fn rollback_reports_the_failure_and_requires_a_manual_retry() {
    let source = Arc::new(Fixture {
        rolled_back: true,
        ..Default::default()
    });
    let updates = desktop(source.clone(), UpdateMode::Automatic);
    updates.scheduled();
    let failure = finished(&updates);
    assert_eq!(failure.phase, Phase::Failed);
    assert!(failure.error.as_deref().unwrap().contains("Retry"));
    updates.retry_download();
    assert_eq!(finished(&updates), failure);
    assert_eq!(source.downloads.load(Ordering::SeqCst), 0);
    updates.request(Action::Stage);
    assert_eq!(finished(&updates).phase, Phase::Staged);
}

#[test]
fn automatic_mode_stages_only_scheduled_updates() {
    let source = Arc::new(Fixture::default());
    let updates = desktop(source.clone(), UpdateMode::Automatic);
    updates.request(Action::Check);
    assert_eq!(finished(&updates).phase, Phase::Available);
    updates.scheduled();
    assert_eq!(finished(&updates).phase, Phase::Staged);
    assert_eq!(source.downloads.load(Ordering::SeqCst), 1);
}

#[test]
fn automatic_install_needs_five_continuous_minutes_without_clients() {
    let start = Instant::now();
    let mut clients = Clients::default();
    clients.staged(start);
    let at = |seconds| start + Duration::from_secs(seconds);
    assert!(!clients.ready(Component::Gui, false, 0, at(299)));
    assert!(clients.ready(Component::Gui, false, 0, at(300)));

    // Even a command that starts and finishes between installer polls resets the timer.
    assert!(clients.connect());
    assert!(!clients.ready(Component::Gui, false, 0, at(301)));
    clients.disconnect(at(301));
    assert!(!clients.ready(Component::Gui, false, 0, at(600)));
    assert!(clients.ready(Component::Gui, false, 0, at(601)));
    assert!(clients.connect());
    assert!(clients.ready(Component::Gui, false, 1, at(601)));
}

#[test]
fn manual_install_waits_for_commands_but_not_watches() {
    let updates = desktop(Arc::new(Fixture::default()), UpdateMode::Manual);
    updates.request(Action::Stage);
    assert!(finished(&updates).restart_desktop);
    let later = Instant::now() + Duration::from_secs(301);
    let ready = |manual, installer| {
        updates
            .clients
            .lock()
            .unwrap()
            .ready(Component::Gui, manual, installer, later)
    };

    let mut activity = Activity::connect(&updates.clients).unwrap();
    activity.streaming(Some(Component::Cli));
    activity.streaming(Some(Component::Cli));
    let command = Activity::connect(&updates.clients).unwrap();
    assert!(!ready(true, 0));
    drop(command);
    assert!(ready(true, 0));
    assert!(!ready(false, 0));
    activity.streaming(None);
    assert!(!ready(true, 0));

    let _installer = Activity::connect(&updates.clients).unwrap();
    assert!(!ready(true, 1));
    activity.streaming(Some(Component::Cli));
    assert!(ready(true, 1));
    drop(activity);
    assert!(ready(true, 1));
}

#[test]
fn installer_reopens_only_a_desktop_that_saved_its_session() {
    let updates = desktop(Arc::new(Fixture::default()), UpdateMode::Manual);
    updates.request(Action::Reopen);
    updates.request(Action::Stage);
    assert!(finished(&updates).restart_desktop);
    assert_eq!(
        updates.state.lock().unwrap().trigger(),
        install::Trigger::Manual
    );
    assert!(updates.request(Action::Reopen).restart_desktop);
    assert_eq!(
        updates.state.lock().unwrap().trigger(),
        install::Trigger::Reopen
    );
}

#[test]
fn only_a_verified_explicit_update_restarts_the_desktop() {
    let updates = desktop(Arc::new(Fixture::default()), UpdateMode::Automatic);
    updates.scheduled();
    assert!(!finished(&updates).restart_desktop);
    assert!(!updates.ready(&updates.state.lock().unwrap(), 0));
    assert!(updates.request(Action::Stage).restart_desktop);
    assert!(updates.ready(&updates.state.lock().unwrap(), 0));
    assert!(updates.request(Action::Status).restart_desktop);
}

#[test]
fn automatic_handoff_requires_background_and_rechecks_preference() {
    use std::io::Read;
    let updates = desktop(Arc::new(Fixture::default()), UpdateMode::Automatic);
    updates.scheduled();
    let staged = finished(&updates);
    assert_eq!(staged.phase, Phase::Staged);
    assert!(staged.waiting_for_background);
    assert!(!staged.requested);
    {
        let state = updates.state.lock().unwrap();
        assert_eq!(state.trigger(), install::Trigger::Automatic);
        assert!(state.handoff(true).is_none());
        let package = state.handoff(false).unwrap();
        let mut bytes = Vec::new();
        (&package.file).read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"abc");
    }
    updates.configure(UpdateMode::Manual);
    assert!(updates.state.lock().unwrap().handoff(false).is_none());
    assert!(updates.request(Action::Stage).requested);
    assert!(updates.state.lock().unwrap().handoff(true).is_some());
}

#[test]
fn updating_cli_does_not_stage_or_restart_desktop() {
    let updates = Updates::new(Arc::new(Fixture::default()));
    updates.request(Component::Cli, Action::Stage);
    let cli = finished(&updates.cli);
    let mut dashboard = updates.connect().unwrap();
    dashboard.streaming(Some(Component::Gui));
    assert!(updates.cli.ready(&updates.cli.state.lock().unwrap(), 0));
    assert_eq!(cli.phase, Phase::Staged);
    assert!(!cli.restart_desktop);
    assert_eq!(
        cli.package.unwrap(),
        release::filename("v99.0.0", Component::Cli)
    );
    assert_eq!(
        updates.request(Component::Gui, Action::Status).phase,
        Phase::Idle
    );
}

#[test]
fn automatic_updates_follow_each_clients_preference() {
    let source = Arc::new(Fixture::default());
    let updates = Updates::new(source.clone());
    updates.configure(&serde_json::from_str(r#"{"cli_updates":"manual"}"#).unwrap());
    updates.cli.scheduled();
    updates.gui.scheduled();
    assert_eq!(finished(&updates.cli).phase, Phase::Available);
    assert_eq!(
        finished(&updates.gui).package.unwrap(),
        release::filename("v99.0.0", Component::Gui)
    );
    assert_eq!(source.downloads.load(Ordering::SeqCst), 1);
    updates.configure(&serde_json::from_str(r#"{"updates":"manual"}"#).unwrap());
    assert!(finished(&updates.cli).waiting_for_background);
    assert!(!finished(&updates.gui).waiting_for_background);
}

#[test]
fn manual_background_and_explicit_checks_only_report_availability() {
    let source = Arc::new(Fixture::default());
    let updates = desktop(source.clone(), UpdateMode::Manual);
    updates.scheduled();
    assert_eq!(finished(&updates).phase, Phase::Available);
    updates.request(Action::Check);
    let status = finished(&updates);
    assert_eq!(status.version.as_deref(), Some("v99.0.0"));
    assert_eq!(source.checks.load(Ordering::SeqCst), 2);
    assert_eq!(source.downloads.load(Ordering::SeqCst), 0);
}
