//! The same executable can be a client or the resident process. Only the
//! listener that claimed the OS-user endpoint may start monitoring.
#[cfg(unix)]
#[path = "unix.rs"]
mod local;
#[cfg(windows)]
#[path = "windows.rs"]
mod local;

mod alerts;
mod installation;
mod protocol;
pub use protocol::incompatible;
#[cfg(test)]
mod compatibility_tests;
pub use installation::Component;
mod autostart;
pub mod shortcut;
mod tray;
pub mod update;
pub use alerts::{Alert, AlertDevice, AlertTarget, Condition, Trigger};
pub use tray::show as open_gui;
mod devices;
pub use devices::{DeviceDetails, DeviceUser};
mod inspect;
pub use inspect::Point as HistoryPoint;
mod live;
pub use live::{
    Dashboard, Device, IgnoreTarget, Job, JobDevice, Jobs, Outcome, Reconnect, RuleStatus, Server,
    Settings, State, Status, StatusOptions,
};
use local::{Endpoint, Stream};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    env,
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process, thread,
    time::{Duration, Instant},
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

pub struct Client {
    conn: Connection,
    isolated: Option<PathBuf>,
    stop_token: u128,
}

impl Client {
    pub fn connect() -> io::Result<Option<Self>> {
        Self::connect_for_update()?.map(Self::negotiate).transpose()
    }

    /// Updates and installer probes use the stable control messages even when
    /// monitoring requests and settings are no longer compatible.
    pub fn connect_for_update() -> io::Result<Option<Self>> {
        Self::attach(&endpoint(home().as_deref())?, None)
    }

    pub fn connect_isolated(home: &Path) -> io::Result<Option<Self>> {
        Self::attach(&endpoint(Some(home))?, Some(home))?
            .map(Self::negotiate)
            .transpose()
    }

    fn attach(endpoint: &Endpoint, isolated: Option<&Path>) -> io::Result<Option<Self>> {
        let stop_token = stop_token(isolated)?;
        Ok(endpoint.connect()?.map(|stream| Self {
            conn: BufReader::new(stream),
            isolated: isolated.map(Path::to_owned),
            stop_token,
        }))
    }

    /// Inventory-only requests can run before monitoring starts. Once running,
    /// the resident's committed settings determine visibility for every client.
    pub fn inventory() -> io::Result<(Vec<String>, crate::settings::Organization)> {
        let Some(mut client) = Self::connect()? else {
            return crate::inventory::current();
        };
        let (aliases, settings, _) = client.settings()?;
        Ok((aliases, settings.organization))
    }

    fn settings(&mut self) -> io::Result<(Vec<String>, Settings, u64)> {
        send(&mut self.conn, Request::Inventory)?;
        receive(&mut self.conn)
    }

    /// Apply a single edit to committed settings without starting monitoring.
    pub fn edit(edit: impl FnOnce(&[String], &mut Settings) -> io::Result<()>) -> io::Result<()> {
        let _guard = startup_lock()?;
        if let Some(mut client) = Self::connect()? {
            let (aliases, mut settings, revision) = client.settings()?;
            edit(&aliases, &mut settings)?;
            return client.commit(revision, settings).map(drop);
        }
        let (sources, mut file, fields) = crate::inventory::open()?;
        let aliases = sources.aliases;
        let mut document = live::Document::open(fields)?;
        document
            .settings
            .organization
            .register(aliases.iter().map(String::as_str));
        let previous = document.settings.organization.clone();
        edit(&aliases, &mut document.settings)?;
        document.reconcile_alerts(Some(&previous));
        file.save(&document)
    }

    pub fn start() -> io::Result<Self> {
        Self::start_for_update()?.negotiate()
    }

    /// Even when this desktop cannot read the layout, a newer resident may
    /// understand it and offer a way to update the desktop.
    pub fn check_compatibility() -> io::Result<()> {
        if installation::Installed::newer_resident().is_some() {
            Self::start().map(drop)
        } else {
            Self::connect().map(drop)
        }
    }

    pub fn start_for_update() -> io::Result<Self> {
        let generation = match env::var(LAUNCH_GENERATION) {
            Ok(value) => value.parse().map_err(io::Error::other)?,
            Err(_) => stop_token(None)?,
        };
        Self::start_generation(generation)
    }

    fn start_generation(generation: u128) -> io::Result<Self> {
        let endpoint = endpoint(home().as_deref())?;
        let attach = || {
            let client = Self::attach(&endpoint, None)?;
            check_generation(generation, stop_token(None)?)?;
            Ok::<_, io::Error>(client)
        };
        if let Some(client) = attach()? {
            return Ok(client);
        }
        if installation::Installed::newer_resident().is_none() {
            crate::inventory::current::<live::Settings>()?;
        }
        #[cfg(windows)]
        local::launch(generation)?;
        #[cfg(unix)]
        {
            use std::{os::unix::process::CommandExt, process::Stdio};
            let mut command = launch_command(installation::Installed::resident_executable()?)?;
            command
                .arg(ENTRY)
                .arg(generation.to_string())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            // SAFETY: setsid is async-signal-safe and disconnects the controlling terminal.
            unsafe {
                command.pre_exec(|| {
                    if libc::setsid() < 0 {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            let mut child = command.spawn()?;
            thread::spawn(move || {
                let _ = child.wait();
            });
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(client) = attach()? {
                return Ok(client);
            }
            if Instant::now() >= deadline {
                return Err(io::Error::other("Cannot start the Fleetop daemon."));
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn update(
        &mut self,
        component: Component,
        action: update::Action,
    ) -> io::Result<update::Status> {
        send(&mut self.conn, Request::ClientUpdate(component, action))?;
        receive(&mut self.conn)
    }

    pub fn show_gui(&mut self) -> io::Result<()> {
        send(&mut self.conn, Request::ShowGui)?;
        receive::<Result<(), String>>(&mut self.conn)?.map_err(io::Error::other)
    }

    pub fn autostart(&mut self, change: Option<bool>) -> io::Result<bool> {
        send(&mut self.conn, Request::Autostart(change))?;
        receive::<Result<bool, String>>(&mut self.conn)?.map_err(io::Error::other)
    }

    pub fn info(&mut self) -> io::Result<Info> {
        send(&mut self.conn, Request::Info)?;
        receive(&mut self.conn)
    }

    pub fn status(&mut self, aliases: &[String]) -> io::Result<Status> {
        self.subscribe(aliases.to_owned()).next_status()
    }

    pub fn status_with(
        &mut self,
        aliases: &[String],
        options: StatusOptions,
    ) -> io::Result<Status> {
        self.subscribe(aliases.to_owned())
            .with_options(options)
            .next_status()
    }

    pub fn subscribe(&mut self, aliases: Vec<String>) -> Subscription<'_> {
        Subscription {
            client: self,
            aliases,
            after: None,
            options: StatusOptions::default(),
        }
    }

    pub fn dashboard(&mut self) -> DashboardFeed<'_> {
        DashboardFeed {
            client: self,
            after: None,
        }
    }

    fn change(&mut self, change: live::Change) -> io::Result<u64> {
        send(&mut self.conn, Request::Change(change))?;
        receive::<Result<u64, String>>(&mut self.conn)?.map_err(io::Error::other)
    }

    pub fn commit(&mut self, revision: u64, settings: Settings) -> io::Result<u64> {
        self.change(live::Change::Commit {
            revision,
            settings: Box::new(settings),
            preferences: Default::default(),
        })
    }

    pub fn commit_layout(&mut self, revision: u64, layout: &impl Serialize) -> io::Result<u64> {
        let document =
            live::Document::open(serde_json::from_value(serde_json::to_value(layout)?)?)?;
        self.change(live::Change::Commit {
            revision,
            settings: Box::new(document.settings),
            preferences: document.preferences,
        })
    }

    pub fn save_preferences(&mut self, layout: &impl Serialize) -> io::Result<()> {
        let preferences = serde_json::from_value(serde_json::to_value(layout)?)?;
        self.change(live::Change::Preferences(preferences))
            .map(drop)
    }

    pub fn save_final_preferences(layout: &impl Serialize) -> io::Result<()> {
        let _guard = startup_lock()?;
        if let Some(mut client) = Self::connect()? {
            return client.save_preferences(layout);
        }
        let (_, mut file, fields) = crate::inventory::open()?;
        let mut document = live::Document::open(fields)?;
        document.merge_preferences(serde_json::from_value(serde_json::to_value(layout)?)?)?;
        file.save(&document)
    }

    pub fn alerts() -> io::Result<Vec<Alert>> {
        if let Some(mut client) = Self::connect()? {
            send(&mut client.conn, Request::Alerts)?;
            return receive(&mut client.conn);
        }
        let (_, _, fields) = crate::inventory::open()?;
        Ok(live::Document::open(fields)?.alerts)
    }

    pub fn remove_alert(id: &str) -> io::Result<()> {
        let _guard = startup_lock()?;
        if let Some(mut client) = Self::connect()? {
            return client.edit_alert(AlertEdit::Remove(id.into())).map(drop);
        }
        let (_, mut file, fields) = crate::inventory::open()?;
        let mut document = live::Document::open(fields)?;
        document.remove_alert(id)?;
        file.save(&document)
    }

    fn edit_alert(&mut self, edit: AlertEdit) -> io::Result<Option<Alert>> {
        send(&mut self.conn, Request::EditAlert(edit))?;
        receive::<Result<Option<Alert>, (bool, String)>>(&mut self.conn)?.map_err(
            |(invalid, message)| {
                if invalid {
                    io::Error::new(io::ErrorKind::InvalidInput, message)
                } else {
                    io::Error::other(message)
                }
            },
        )
    }

    pub fn add_alert(
        &mut self,
        targets: AlertTarget,
        condition: Condition,
    ) -> io::Result<Option<Alert>> {
        self.edit_alert(AlertEdit::Set {
            targets,
            armed: true,
            condition,
        })
    }

    pub fn set_alert(&mut self, alias: &str, armed: bool) -> io::Result<Option<Alert>> {
        self.set_fixed_alert(vec![alias.to_owned()], armed)
    }

    pub fn set_fixed_alert(
        &mut self,
        targets: Vec<String>,
        armed: bool,
    ) -> io::Result<Option<Alert>> {
        self.edit_alert(AlertEdit::Set {
            targets: AlertTarget::Fixed(targets),
            armed,
            condition: Condition::AnyFree,
        })
    }

    pub fn ignore(alias: String, pid: u32) -> io::Result<()> {
        let mut client = Self::start()?;
        let mut lease = client.subscribe(vec![alias.clone()]);
        lease.next_status()?;
        lease
            .client
            .change(live::Change::Ignore {
                alias,
                pid,
                expected: None,
            })
            .map(drop)
    }

    pub fn ignore_selected(&mut self, target: IgnoreTarget) -> io::Result<()> {
        self.change(live::Change::Ignore {
            alias: target.alias.clone(),
            pid: target.pid,
            expected: Some(target),
        })
        .map(drop)
    }

    pub fn unignore(alias: String, id: String) -> io::Result<()> {
        Self::edit(|_, settings| settings.unignore(&alias, &id))
    }

    pub fn reconnect(&mut self, aliases: Vec<String>) -> io::Result<()> {
        self.request_reconnect(aliases, false).map(drop)
    }

    pub fn reconnect_and_wait(&mut self, aliases: Vec<String>) -> io::Result<Vec<Reconnect>> {
        self.request_reconnect(aliases, true)
    }

    fn request_reconnect(
        &mut self,
        aliases: Vec<String>,
        wait: bool,
    ) -> io::Result<Vec<Reconnect>> {
        send(&mut self.conn, Request::Reconnect { aliases, wait })?;
        receive(&mut self.conn)
    }

    pub fn restart() -> io::Result<Self> {
        let generation = stop_token(None)?;
        crate::inventory::current::<live::Settings>()?;
        if let Some(client) = Self::connect()? {
            client.finish(Request::Restart)?;
        }
        Self::recover(generation)
    }

    fn recover(generation: u128) -> io::Result<Self> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match Self::start_generation(generation)?.negotiate() {
                Ok(client) => return Ok(client),
                Err(error) if incompatible(&error).is_some() => return Err(error),
                Err(error) if Instant::now() >= deadline => return Err(error),
                Err(_) => thread::sleep(Duration::from_millis(20)),
            }
        }
    }

    // Replay only reads. The old cursor and the connection's leases belong
    // to the previous resident, not to its replacement.
    fn frame<T: DeserializeOwned>(
        &mut self,
        after: &mut Option<u64>,
        request: impl Fn(Option<u64>) -> Request,
    ) -> io::Result<T> {
        let read = |conn: &mut Connection, cursor| {
            send(conn, request(cursor))?;
            loop {
                if let Some(frame) = receive::<Option<(u64, T)>>(conn)? {
                    return Ok::<_, io::Error>(frame);
                }
            }
        };
        let (revision, frame) = match read(&mut self.conn, *after) {
            Ok(frame) => frame,
            Err(error) => {
                self.check_stop()?;
                if error.kind() == io::ErrorKind::InvalidData {
                    return Err(error);
                }
                let mut recover = || {
                    let client = match &self.isolated {
                        Some(home) => {
                            Self::connect_isolated(home)?.ok_or(io::ErrorKind::NotConnected)?
                        }
                        None => {
                            // The installer holds this lock across the swap, startup probes
                            // and possible rollback. Never attach a watch to a trial release.
                            drop(startup_lock()?);
                            Self::recover(self.stop_token)?
                        }
                    };
                    check_generation(self.stop_token, client.stop_token)?;
                    *self = client;
                    read(&mut self.conn, None)
                };
                match recover() {
                    Ok(frame) => frame,
                    Err(e) if incompatible(&e).is_some() => return Err(e),
                    Err(e) => {
                        self.check_stop()?;
                        return Err(io::Error::other(format!(
                            "Cannot reconnect to the Fleetop daemon: {e}"
                        )));
                    }
                }
            }
        };
        *after = Some(revision);
        Ok(frame)
    }

    fn check_stop(&self) -> io::Result<()> {
        check_generation(self.stop_token, stop_token(self.isolated.as_deref())?)
    }

    pub fn stop() -> io::Result<()> {
        if let Some(client) = Self::connect()? {
            client.shutdown()?;
        }
        Ok(())
    }

    pub fn shutdown(self) -> io::Result<()> {
        let generation = self.stop_token;
        let isolated = self.isolated.clone();
        self.finish(Request::Shutdown)?;
        // EOF alone could be a crash before the request reached the resident.
        if stop_token(isolated.as_deref())? == generation {
            return Err(io::Error::other("Fleetop did not confirm the stop."));
        }
        Ok(())
    }

    fn finish(mut self, request: Request) -> io::Result<()> {
        let installing = matches!(request, Request::Install(_));
        send(&mut self.conn, request)?;
        if installing && !receive::<bool>(&mut self.conn)? {
            return Err(io::Error::other("Update handoff denied."));
        }
        let mut error = String::new();
        match self.conn.read_line(&mut error) {
            Ok(0) => Ok(()),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset
                ) =>
            {
                Ok(())
            }
            Err(e) => Err(e),
            _ => Err(io::Error::other(error.trim().to_owned())),
        }
    }
}

pub struct DashboardFeed<'a> {
    client: &'a mut Client,
    after: Option<u64>,
}

impl DashboardFeed<'_> {
    pub fn next_frame(&mut self) -> io::Result<Dashboard> {
        self.client.frame(&mut self.after, Request::Dashboard)
    }
}

pub struct Subscription<'a> {
    client: &'a mut Client,
    aliases: Vec<String>,
    after: Option<u64>,
    options: StatusOptions,
}

impl Drop for Subscription<'_> {
    fn drop(&mut self) {
        if self.after.is_some() && (self.options.watch || !self.aliases.is_empty()) {
            let _ = send(&mut self.client.conn, Request::Release);
        }
    }
}

impl Subscription<'_> {
    pub fn with_options(mut self, options: StatusOptions) -> Self {
        self.options = options;
        self
    }

    pub fn next_status(&mut self) -> io::Result<Status> {
        self.read(true)
    }

    /// Long output intervals must not keep a stopped watch alive.
    pub fn refresh_after(&mut self, delay: Duration) -> io::Result<Status> {
        let start = Instant::now();
        while let Some(remaining) = delay.checked_sub(start.elapsed()) {
            thread::sleep(remaining.min(Duration::from_millis(250)));
            self.client.check_stop()?;
        }
        self.refresh()
    }

    /// Read the latest frame without waiting for another observation.
    pub fn refresh(&mut self) -> io::Result<Status> {
        self.read(false)
    }

    fn read(&mut self, wait: bool) -> io::Result<Status> {
        if self.after.is_none() && !self.options.scope.groups.is_empty() {
            self.options
                .scope
                .bind(&self.client.settings()?.1.organization);
        }
        self.client.frame(&mut self.after, |after| Request::Status {
            aliases: self.aliases.clone(),
            after,
            options: self.options.clone(),
            wait,
        })
    }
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
    let document = live::Document::open(fields)?;
    shortcut::configure(&document.preferences);
    let executor = async_executor::LocalExecutor::new();
    let live = live::Live::start(sources, file, document);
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
            let Some(mut activity) = updates.connect() else {
                continue;
            };
            let (updates, live, stop) = (updates.clone(), live.clone(), stop.clone());
            let changes = changes.clone();
            thread::spawn(move || {
                let mut conn = BufReader::new(stream);
                // A watch must not reuse a pre-request sample after its initial timeout.
                let mut requested = None;
                let mut leased = Vec::new();
                let change = |change| {
                    let (reply, result) = async_channel::bounded(1);
                    changes.send_blocking((change, reply)).ok()?;
                    result.recv_blocking().ok()
                };
                let mut lease = |aliases: &[String]| {
                    if leased == aliases {
                        return true;
                    }
                    leased = aliases.to_vec();
                    change(live::Change::Lease {
                        client: thread::current().id(),
                        aliases: leased.clone(),
                    })
                    .is_some()
                };
                let mut recording = false;
                while let Ok(request) = receive(&mut conn) {
                    activity.streaming(match &request {
                        Request::Dashboard(_) => Some(Component::Gui),
                        Request::Status { options, .. } if options.watch => Some(Component::Cli),
                        _ => None,
                    });
                    let result = match request {
                        Request::Shortcuts => {
                            shortcut::subscribe(conn);
                            break;
                        }
                        Request::RecordShortcut(start) => {
                            let change = (start != recording).then_some(start);
                            recording = start;
                            send(&mut conn, shortcut::recording(change))
                        }
                        #[cfg(debug_assertions)]
                        Request::SimulateShortcut(pressed) => {
                            shortcut::simulate(pressed);
                            send(&mut conn, ())
                        }
                        Request::ShowGui => {
                            send(&mut conn, tray::show().map_err(|e| e.to_string()))
                        }
                        Request::Autostart(change) => send(
                            &mut conn,
                            autostart::preference(change).map_err(|e| e.to_string()),
                        ),
                        // Releases through 1.0.3 don't identify the requesting client.
                        Request::LegacyUpdate(_) => send(
                            &mut conn,
                            update::Status::failed(format!(
                                "Reinstall just the CLI or desktop app you are using from {} to enable independent updates.",
                                update::RELEASES
                            )),
                        ),
                        Request::ClientUpdate(component, action) => {
                            if let update::Action::SetMode(mode) = action {
                                let fields =
                                    [(component.preference().to_owned(), serde_json::json!(mode))]
                                        .into_iter()
                                        .collect();
                                let Some(result) = change(live::Change::Preferences(fields)) else {
                                    break;
                                };
                                if let Err(error) = result {
                                    if send(&mut conn, update::Status::failed(error)).is_err() {
                                        break;
                                    }
                                    continue;
                                }
                            }
                            send(&mut conn, updates.request(component, action))
                        }
                        Request::Info => {
                            send(&mut conn, protocol::hello(live.info(updates.clients())))
                        }
                        Request::Alerts => send(&mut conn, live.alerts()),
                        Request::EditAlert(edit) => send(
                            &mut conn,
                            live.edit_alert(edit).map_err(|e| {
                                (e.kind() == io::ErrorKind::InvalidInput, e.to_string())
                            }),
                        ),
                        Request::Inventory => {
                            if change(live::Change::Discover).is_none() {
                                break;
                            }
                            send(&mut conn, live.inventory())
                        }
                        Request::Status {
                            aliases,
                            after,
                            mut options,
                            wait,
                        } => {
                            let started = Instant::now();
                            if after.is_none() {
                                requested = options.fresh.then(time::OffsetDateTime::now_utc);
                                if change(live::Change::Discover).is_none() {
                                    break;
                                }
                            }
                            if !lease(&aliases) {
                                break;
                            }
                            options.timeout = options.timeout.saturating_sub(started.elapsed());
                            let frame = if wait {
                                // A blocked read cannot notice a killed client. Probe the pipe
                                // while waiting so its explicit aliases are released promptly.
                                live.status(&aliases, after, requested, &options, || {
                                    send(&mut conn, None::<(u64, Status)>)
                                })
                            } else {
                                Ok(live.refresh(&aliases, &options, requested))
                            };
                            frame.and_then(|frame| send(&mut conn, Some(frame)))
                        }
                        Request::Dashboard(after) => send(&mut conn, live.dashboard(after)),
                        Request::Release => {
                            lease(&[]);
                            Ok(())
                        }
                        Request::Reconnect { aliases, wait } => {
                            send(&mut conn, live.reconnect(&aliases, wait))
                        }
                        Request::Change(edit) => {
                            let Some(result) = change(edit) else {
                                break;
                            };
                            send(&mut conn, result)
                        }
                        Request::Install(work) => {
                            let granted = updates.authorize(&work);
                            if send(&mut conn, granted).is_err() || !granted {
                                if granted {
                                    updates.release();
                                }
                                break;
                            }
                            let _ = stop.send_blocking(Ok(conn));
                            return;
                        }
                        Request::Restart | Request::Shutdown => {
                            if matches!(request, Request::Shutdown)
                                && let Err(e) = startup_lock().and_then(|_guard| mark_stopped())
                            {
                                let _ = writeln!(conn.get_mut(), "Cannot stop Fleetop: {e}");
                                break;
                            }
                            let _ = stop.send_blocking(Ok(conn));
                            break;
                        }
                    };
                    if result.is_err() {
                        break;
                    }
                }
                if recording {
                    shortcut::recording(Some(false));
                }
                lease(&[]);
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
