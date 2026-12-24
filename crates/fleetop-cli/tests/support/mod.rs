use serde_json::Value;
use std::{
    fs,
    process::Command,
    time::{Duration, Instant},
};

pub struct Fleet(pub tempfile::TempDir, pub std::path::PathBuf);

pub fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("FLEETOP_")
        {
            cmd.env_remove(key);
        }
    }
    cmd.env_remove("DISPLAY").env_remove("WAYLAND_DISPLAY");
    cmd
}

impl Drop for Fleet {
    fn drop(&mut self) {
        let root = self.0.path();
        let deadline = Instant::now() + Duration::from_secs(5);
        // Detached children can still be exiting when the pipe reaches EOF.
        loop {
            let cleanup = || {
                if let Some(client) = fleetop_core::daemon::Client::connect_isolated(root)? {
                    client.shutdown()?;
                }
                fs::remove_dir_all(root)
            };
            match cleanup() {
                Ok(()) => return,
                Err(_) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                Err(e) if std::thread::panicking() => {
                    eprintln!("cannot clean fixture {root:?}: {e}");
                    return;
                }
                Err(e) => panic!("cannot clean fixture {root:?}: {e}"),
            }
        }
    }
}

impl Fleet {
    pub fn new() -> Self {
        Self(
            tempfile::Builder::new()
                .prefix("fleetop-test-")
                .tempdir()
                .unwrap(),
            env!("CARGO_BIN_EXE_fleetop").into(),
        )
    }

    pub fn configure(&self, config: &str, settings: &str) {
        let dir = self.0.path();
        fs::create_dir_all(dir.join(".ssh")).unwrap();
        fs::create_dir_all(dir.join("Fleetop")).unwrap();
        fs::write(dir.join(".ssh/config"), config).unwrap();
        fs::write(dir.join("Fleetop/layout.json"), settings).unwrap();
        assert!(
            command("rustc")
                .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/ssh.rs"))
                .arg("--out-dir")
                .arg(dir)
                .status()
                .unwrap()
                .success()
        );
    }

    pub fn frame(&self, alias: &str, frame: &str) {
        fs::write(self.0.path().join(format!("{alias}.sample")), frame).unwrap();
    }

    pub fn sample(&self, alias: &str, mib: u64) {
        fs::write(
            self.0.path().join(format!("{alias}.sample")),
            mib.to_string(),
        )
        .unwrap();
    }

    pub fn wait_for(&self, name: &str) {
        let start = Instant::now();
        while !self.0.path().join(name).exists() {
            assert!(start.elapsed() < Duration::from_secs(5), "missing {name}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn sessions(&self, alias: &str) -> usize {
        fs::read_to_string(self.0.path().join(format!("{alias}.sessions")))
            .unwrap_or_default()
            .lines()
            .count()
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
