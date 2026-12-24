use std::{
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

pub struct Fleet(pub Home, pub PathBuf);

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
    cmd.env_remove("DISPLAY").env_remove("WAYLAND_DISPLAY").env("FLEETOP_TEST_FENCED", "1");
    cmd
}

const OWNER_ARGS: [&str; 4] = [
    "--exact",
    "support::own_fixture",
    "--ignored",
    "--nocapture",
];

// The runner may be interrupted without unwinding. Give a separate process
// ownership of the directory; its stdin closes even on abrupt runner exit.
pub struct Home {
    root: PathBuf,
    owner: Child,
}

impl Home {
    pub fn path(&self) -> &Path {
        &self.root
    }

    fn new() -> Self {
        let mut cmd = command(std::env::current_exe().unwrap());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        let owner = cmd
            .args(OWNER_ARGS)
            .env("FLEETOP_TEST_OWNER", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut home = Self {
            root: PathBuf::new(),
            owner,
        };
        home.root = BufReader::new(home.owner.stdout.as_mut().unwrap())
            .lines()
            .map(Result::unwrap)
            .find_map(|line| serde_json::from_str::<PathBuf>(&line).ok())
            .expect("fixture owner did not start");
        home
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        // wait closes stdin before blocking.
        let result = self.owner.wait();
        if !matches!(result, Ok(status) if status.success()) && !std::thread::panicking() {
            panic!("fixture cleanup failed for {:?}: {result:?}", self.root);
        }
    }
}

#[test]
#[ignore = "owns one isolated home while the test runner holds the pipe"]
fn own_fixture() {
    if std::env::var_os("FLEETOP_TEST_OWNER").is_none() || !std::env::args().skip(1).eq(OWNER_ARGS)
    {
        return;
    }
    let dir = tempfile::Builder::new()
        .prefix("fleetop-test-")
        .tempdir()
        .unwrap();
    let root = dir.path();
    let fence = root.join("fixture.lock");
    fs::File::create(&fence).unwrap();
    println!("\n{}", serde_json::to_string(root).unwrap());
    std::io::copy(&mut std::io::stdin(), &mut std::io::sink()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    // Detached children can still be exiting when the pipe reaches EOF.
    loop {
        let cleanup = || {
            // The installer owns the startup lock across the gap between residents.
            let lock = root.join("Fleetop/layout.startup.lock");
            if root.join("test-install").exists() && lock.exists() {
                fs::File::options()
                    .write(true)
                    .open(lock)?
                    .try_lock()
                    .map_err(std::io::Error::other)?;
            }
            if fence.exists() {
                let gate = fs::File::options().write(true).open(&fence)?;
                gate.try_lock().map_err(std::io::Error::other)?;
                fs::remove_file(&fence)?;
            }
            if let Some(client) = Client::connect_isolated(root)? {
                client.shutdown()?;
            }
            fs::remove_dir_all(root)
        };
        match cleanup() {
            Ok(()) => return,
            Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => panic!("cannot clean fixture {root:?}: {e}"),
        }
    }
}

impl Fleet {
    pub fn new() -> Self {
        Self(
            Home::new(),
            option_env!("CARGO_BIN_EXE_fleetop")
                .unwrap_or_default()
                .into(),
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
                .arg(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../fleetop-cli/tests/support/ssh.rs"
                ))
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
}
