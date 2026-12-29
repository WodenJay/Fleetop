//! The same executable can be a client or the resident process. Only the
//! listener that claimed the OS-user endpoint may start monitoring.
#[cfg(unix)]
#[path = "unix.rs"]
mod local;
#[cfg(windows)]
#[path = "windows.rs"]
mod local;

mod alerts;
mod client;
pub use client::{Client, DashboardFeed, Subscription};
mod installation;
mod protocol;
mod session;
pub use protocol::incompatible;
#[cfg(test)]
mod compatibility_tests;
pub use installation::Component;
mod autostart;
#[cfg(any(unix, test))]
mod cold_peek;
#[cfg(windows)]
mod peek_key;
pub mod shortcut;
mod tray;
pub mod update;
pub use alerts::{Alert, AlertDevice, AlertState, AlertTarget, Condition, Trigger};
pub use tray::show as open_gui;
mod document;
pub use document::{Monitoring, Settings};
mod usage;
pub use usage::NetworkUsage;
mod live;
pub use live::{Dashboard, Outcome, Reconnect};
mod status;
use local::{Endpoint, Stream};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
pub use status::{
    Device, DeviceDetails, DeviceUser, HistoryPoint, IgnoreTarget, Job, JobDevice, Jobs,
    RuleStatus, Server, State, Status, StatusOptions,
};
use std::{
    env,
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process, thread,
};

const ENTRY: &str = "--fleetop-resident";
const LAUNCH_GENERATION: &str = "FLEETOP_LAUNCH_GENERATION";

fn missing_desktop() -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        "Fleetop desktop is not installed. Download and run the desktop app once.",
    )
}

fn gui_executable() -> io::Result<PathBuf> {
    if (update::DISTRIBUTION || home().is_some())
        && let Some(gui) = Component::Gui.installed()?
    {
        return Ok(gui.path);
    }
    if update::DISTRIBUTION && home().is_none() {
        return Err(missing_desktop());
    }
    let name = format!("fleetop-gui{}", env::consts::EXE_SUFFIX);
    Ok(env::current_exe()?.with_file_name(name))
}

#[cfg(unix)]
fn launch_command(exe: PathBuf) -> io::Result<process::Command> {
    // A temporary AppImage mount goes away with the launching client.
    #[cfg(target_os = "linux")]
    {
        if let Some(image) = appimage(&exe)? {
            return Ok(appimage_command(&image));
        }
        if Component::Gui
            .installed()
            .ok()
            .flatten()
            .is_some_and(|gui| gui.path == exe)
            || Component::Gui.resident().is_some_and(|gui| gui.path == exe)
        {
            return Ok(appimage_command(&exe));
        }
    }
    Ok(process::Command::new(exe))
}

#[cfg(target_os = "linux")]
fn appimage_command(path: &Path) -> process::Command {
    let mut command = process::Command::new(path);
    command
        .env_remove("APPDIR")
        .env_remove("APPIMAGE")
        .env_remove("ARGV0")
        .arg("--appimage-extract-and-run");
    command
}

#[cfg(target_os = "linux")]
pub fn appimage(exe: &Path) -> io::Result<Option<PathBuf>> {
    if !env::var_os("APPDIR").is_some_and(|dir| exe.starts_with(dir)) {
        return Ok(None);
    }
    let image = env::var_os("APPIMAGE").ok_or_else(|| io::Error::other("Missing AppImage path"))?;
    std::fs::canonicalize(image).map(Some)
}

#[cfg(unix)]
use local::endpoint;

#[cfg(windows)]
fn endpoint(home: Option<&Path>) -> io::Result<Endpoint> {
    let Some(home) = home else {
        return Endpoint::new("");
    };
    // Isolated inventories must never attach to the installed instance.
    let path = home.canonicalize()?;
    let digest = ring::digest::digest(&ring::digest::SHA256, path.as_os_str().as_encoded_bytes());
    let id = u128::from_be_bytes(digest.as_ref()[..16].try_into().unwrap());
    Endpoint::new(&format!("-{id:032x}"))
}

fn home() -> Option<PathBuf> {
    env::var_os("FLEETOP_HOME").map(Into::into)
}

#[derive(Serialize, Deserialize)]
pub struct Info {
    pub running: bool,
    pub pid: u32,
    pub version: String,
    pub uptime_seconds: u64,
    pub clients: usize,
    pub monitored: usize,
    pub connected: usize,
    pub reconnecting: usize,
}

#[derive(Serialize, Deserialize)]
enum AlertEdit {
    Set {
        targets: AlertTarget,
        armed: bool,
        condition: Condition,
    },
    Remove(String),
}

#[derive(Serialize, Deserialize)]
enum Request {
    Info,
    #[serde(rename = "Update")]
    LegacyUpdate(String),
    ClientUpdate(Component, update::Action),
    Install(PathBuf),
    Autostart(Option<bool>),
    ShowGui,
    Shortcuts,
    RecordShortcut(bool),
    #[cfg(debug_assertions)]
    SimulateShortcut(bool),
    Inventory,
    Alerts,
    EditAlert(AlertEdit),
    Dashboard(Option<u64>),
    SyncStats,
    Release,
    Change(live::Change),
    Reconnect {
        aliases: Vec<String>,
        wait: bool,
    },
    Status {
        aliases: Vec<String>,
        after: Option<u64>,
        options: StatusOptions,
        wait: bool,
    },
    Restart,
    Shutdown,
}

type Connection = BufReader<Stream>;

fn send(conn: &mut Connection, value: impl Serialize) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(&value)?;
    bytes.push(b'\n');
    conn.get_mut().write_all(&bytes)
}

fn receive<T: DeserializeOwned>(conn: &mut Connection) -> io::Result<T> {
    let mut line = Vec::new();
    conn.take(64 * 1024 * 1024).read_until(b'\n', &mut line)?;
    if line.last() != Some(&b'\n') {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(serde_json::from_slice(&line)?)
}

// A sleeping watch can miss both the stop and a subsequent explicit start.
// Rotate this token only on deliberate shutdown, before any pipe closes.
fn stop_path(isolated: Option<&Path>) -> io::Result<PathBuf> {
    if let Some(root) = isolated {
        return Ok(root.join("Fleetop/daemon.stop"));
    }
    crate::settings::path()
        .map(|p| p.with_file_name("daemon.stop"))
        .ok_or_else(|| io::Error::other("No settings directory"))
}

fn stop_token(isolated: Option<&Path>) -> io::Result<u128> {
    match std::fs::read_to_string(stop_path(isolated)?) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(0),
        result => result?.parse().map_err(io::Error::other),
    }
}

fn check_generation(expected: u128, current: u128) -> io::Result<()> {
    if current != expected {
        return Err(io::Error::new(
            io::ErrorKind::ConnectionAborted,
            "Fleetop was intentionally stopped.",
        ));
    }
    Ok(())
}

fn mark_stopped() -> io::Result<()> {
    let path = stop_path(None)?;
    let dir = path.parent().unwrap();
    std::fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    write!(
        file,
        "{}",
        time::OffsetDateTime::now_utc().unix_timestamp_nanos()
    )?;
    file.persist(path)?;
    Ok(())
}

pub fn entry(component: Component) {
    if env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--fleetop-install")
    {
        if let Err(error) = update::install() {
            eprintln!("Update failed: {error:#}");
            process::exit(1);
        }
        process::exit(0);
    }
    if matches!(
        env::args_os().nth(1).as_deref().and_then(|a| a.to_str()),
        Some(ENTRY | "--autostart" | "--fleetop-resume")
    ) {
        if env::args_os()
            .nth(1)
            .is_some_and(|arg| arg == "--autostart")
            && installation::Installed::newer_resident().is_some()
        {
            process::exit(if Client::start_for_update().is_ok() {
                0
            } else {
                1
            });
        }
        // Keep the restart request open until process exit. Releasing it
        // earlier lets its caller reconnect to this run's dying listener.
        let result = serve();
        process::exit(if result.is_ok() { 0 } else { 1 });
    }
    let register = env::args_os()
        .nth(1)
        .is_some_and(|s| s == "--register-install");
    if register
        || (update::DISTRIBUTION
            && home().is_none()
            && !env::args_os().skip(1).any(|arg| {
                matches!(
                    arg.to_str(),
                    Some("--version" | "-V" | "--help" | "-h" | "help")
                )
            }))
    {
        // CLI installation is explicit. Ordinary queries, including update --check,
        // must never start monitoring or stage an upgrade as a side effect.
        if let Err(error) = component.register(register) {
            eprintln!("Cannot register Fleetop: {error}");
            if register {
                process::exit(1);
            }
        }
        if register {
            process::exit(0);
        }
    }
}

// Exclude startup between the offline ownership check and atomic replacement.
fn startup_lock() -> io::Result<std::fs::File> {
    let path = crate::settings::path().ok_or_else(|| io::Error::other("No settings directory"))?;
    std::fs::create_dir_all(path.parent().unwrap())?;
    let lock = std::fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("startup.lock"))?;
    lock.lock()?;
    Ok(lock)
}

// A detached child may first run after its test runner has exited. Fence
// directory creation through listener publication against fixture teardown.
fn fixture_guard() -> io::Result<Option<std::fs::File>> {
    let Some(root) = home().filter(|_| env::var_os("FLEETOP_TEST_FENCED").is_some()) else {
        return Ok(None);
    };
    let path = root.join("fixture.lock");
    let gate = std::fs::File::open(&path)?;
    gate.lock_shared()?;
    path.metadata()?;
    Ok(Some(gate))
}

fn serve() -> io::Result<Connection> {
    let fixture = fixture_guard()?;
    // During a coordinated replacement the helper holds the startup lock until acknowledgment.
    let resume = env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--fleetop-resume");
    let guard = (!resume).then(startup_lock).transpose()?;
    // A delayed recovery process can win the singleton after a deliberate stop.
    let generation = stop_token(None)?;
    if !resume && let Some(expected) = env::args().nth(2) {
        check_generation(expected.parse().map_err(io::Error::other)?, generation)?;
    }
    let endpoint = endpoint(home().as_deref())?;
    #[cfg(windows)]
    let listener = endpoint.listen()?;
    // The accept thread outlives monitor, so keep Unix endpoint ownership here.
    #[cfg(unix)]
    let (listener, _owner) = endpoint.listen()?;
    drop(guard);
    drop(fixture);
    tray::run(generation, move || monitor(listener))
}

fn monitor(mut listener: local::Listener) -> io::Result<Connection> {
    let (sources, file, fields) = crate::inventory::open()?;
    let document = document::Document::open(fields)?;
    shortcut::configure(&document.preferences);
    let executor = async_executor::LocalExecutor::new();
    let traffic = crate::transport::Traffic::start(&document.settings.organization);
    let live = live::Live::start(sources, file, document, traffic);
    tray::register_monitor(&live);
    let (changes, pending) = async_channel::unbounded();
    let resident = live.clone();
    let updates = live.updates();
    updates.watch();
    let (stop, stopped) = async_channel::bounded(1);
    thread::spawn(move || {
        loop {
            let stream = match listener.accept() {
                Ok(stream) => stream,
                Err(error) => {
                    let _ = stop.send_blocking(Err(error));
                    return;
                }
            };
            let Some(activity) = updates.connect() else {
                continue;
            };
            let (updates, live, stop) = (updates.clone(), live.clone(), stop.clone());
            let changes = changes.clone();
            thread::spawn(move || {
                let _viewer = live.viewing();
                let session = session::Session::new(changes, activity);
                let _ = session.run(BufReader::new(stream), &live, &updates, &stop);
            });
        }
    });
    let result = futures_lite::future::block_on(executor.run(futures_lite::future::or(
        stopped.recv(),
        async {
            resident.manage(&executor, pending).await;
            Err(async_channel::RecvError)
        },
    )))
    .map_err(io::Error::other)?;
    // Cancel SSH children before releasing the requesting client.
    drop(executor);
    result
}
