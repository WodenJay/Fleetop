use fleetop_core::daemon::Client;
use serde_json::Value;

include!("../../../fleetop-core/tests/support/mod.rs");

impl Fleet {
    #[allow(
        dead_code,
        reason = "Only tests sharing a resident need a second client"
    )]
    pub fn client(&self) -> Client {
        Client::connect_isolated(self.0.path()).unwrap().unwrap()
    }

    #[allow(dead_code, reason = "Only daemon tests observe deferred transfers")]
    pub fn wait_deferred(&self, sample: &str) {
        self.wait_for(sample);
        assert!(!self.0.path().join(format!("{sample}.sent")).exists());
    }

    pub fn cli(&self, args: &[&str]) -> Command {
        let mut cmd = command(&self.1);
        cmd.current_dir(self.0.path())
            .env("FLEETOP_HOME", self.0.path())
            .env("PATH", self.0.path())
            .args(args);
        cmd
    }

    pub fn json(&self, args: &[&str], code: i32) -> Value {
        let output = self.cli(args).arg("--json").output().unwrap();
        assert_eq!(output.status.code(), Some(code), "{output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    }
}
