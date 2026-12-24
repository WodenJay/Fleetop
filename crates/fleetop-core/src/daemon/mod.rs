//! The same executable can be a client or the resident process. Only the
//! listener that claimed the OS-user endpoint may start monitoring.
#[cfg(unix)]
#[path = "unix.rs"]
mod local;
#[cfg(windows)]
#[path = "windows.rs"]
mod local;

mod devices;
pub use devices::{DeviceDetails, DeviceUser};
mod live;
pub use live::{
    Dashboard, Device, Job, JobDevice, Jobs, Outcome, Reconnect, Server, Settings, State, Status,
    StatusOptions,
};
use local::{Endpoint, Stream};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    env,
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const ENTRY: &str = "--fleetop-resident";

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
enum Request {
    Info,
    Inventory,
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

pub struct Client(Connection);

impl Client {
    pub fn connect() -> io::Result<Option<Self>> {
        Self::attach(&endpoint(home().as_deref())?)
    }

    pub fn connect_isolated(home: &Path) -> io::Result<Option<Self>> {
        Self::attach(&endpoint(Some(home))?)
    }

    fn attach(endpoint: &Endpoint) -> io::Result<Option<Self>> {
        Ok(endpoint
            .connect()?
            .map(|stream| Self(BufReader::new(stream))))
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
        send(&mut self.0, Request::Inventory)?;
        receive(&mut self.0)
    }

    /// Apply a single edit to committed settings without starting monitoring.
    pub fn edit(edit: impl FnOnce(&[String], &mut Settings) -> io::Result<()>) -> io::Result<()> {
        let _guard = startup_lock()?;
        if let Some(mut client) = Self::connect()? {
            let (aliases, mut settings, revision) = client.settings()?;
            edit(&aliases, &mut settings)?;
            return client.commit(revision, settings).map(drop);
        }
        let (aliases, mut file, fields) = crate::inventory::open()?;
        let mut document = live::Document::open(fields)?;
        document
            .settings
            .organization
            .register(aliases.iter().map(String::as_str));
        edit(&aliases, &mut document.settings)?;
        file.save(&document)
    }

    pub fn start() -> io::Result<Self> {
        let endpoint = endpoint(home().as_deref())?;
        if let Some(client) = Self::attach(&endpoint)? {
            return Ok(client);
        }
        crate::inventory::current::<live::Settings>()?;
        #[cfg(windows)]
        local::launch()?;
        #[cfg(unix)]
        {
            use std::{
                os::unix::process::CommandExt,
                process::{Command, Stdio},
            };
            let mut command = Command::new(env::current_exe()?);
            command
                .arg(ENTRY)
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
            if let Some(client) = Self::attach(&endpoint)? {
                return Ok(client);
            }
            if Instant::now() >= deadline {
                return Err(io::Error::other("Cannot start the Fleetop daemon."));
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn info(&mut self) -> io::Result<Info> {
        send(&mut self.0, Request::Info)?;
        receive(&mut self.0)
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
        send(&mut self.0, Request::Change(change))?;
        receive::<Result<u64, String>>(&mut self.0)?.map_err(io::Error::other)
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

    pub fn ignore(alias: String, pid: u32) -> io::Result<()> {
        let mut client = Self::start()?;
        let mut lease = client.subscribe(vec![alias.clone()]);
        lease.next_status()?;
        lease
            .client
            .change(live::Change::Ignore { alias, pid })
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
        send(&mut self.0, Request::Reconnect { aliases, wait })?;
        receive(&mut self.0)
    }

    pub fn shutdown(mut self) -> io::Result<()> {
        send(&mut self.0, Request::Shutdown)?;
        let mut byte = [0];
        match self.0.read(&mut byte) {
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
            _ => Err(io::ErrorKind::InvalidData.into()),
        }
    }
}

pub struct DashboardFeed<'a> {
    client: &'a mut Client,
    after: Option<u64>,
}

impl DashboardFeed<'_> {
    pub fn next_frame(&mut self) -> io::Result<Dashboard> {
        send(&mut self.client.0, Request::Dashboard(self.after))?;
        let (revision, frame) = receive(&mut self.client.0)?;
        self.after = Some(revision);
        Ok(frame)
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
        if !self.aliases.is_empty() && self.after.is_some() {
            let _ = send(&mut self.client.0, Request::Release);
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

    /// Read the latest frame without waiting for another observation.
    pub fn refresh(&mut self) -> io::Result<Status> {
        self.read(false)
    }

    fn read(&mut self, wait: bool) -> io::Result<Status> {
        send(
            &mut self.client.0,
            Request::Status {
                aliases: self.aliases.clone(),
                after: self.after,
                options: self.options.clone(),
                wait,
            },
        )?;
        let (revision, status) = loop {
            if let Some(frame) = receive(&mut self.client.0)? {
                break frame;
            }
        };
        self.after = Some(revision);
        Ok(status)
    }
}

pub fn entry() {
    if env::args_os().nth(1).as_deref() == Some(ENTRY.as_ref()) {
        process::exit(if serve().is_ok() { 0 } else { 1 });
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

fn serve() -> io::Result<()> {
    let guard = startup_lock()?;
    let mut listener = endpoint(home().as_deref())?.listen()?;
    drop(guard);
    let (aliases, file, fields) = crate::inventory::open()?;
    let document = live::Document::open(fields)?;
    let executor = async_executor::LocalExecutor::new();
    let live = live::Live::start(aliases, document.settings.clone());
    let (changes, pending) = async_channel::unbounded();
    let resident = live.clone();
    let clients = Arc::new(AtomicUsize::new(0));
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
            let (clients, live, stop) = (clients.clone(), live.clone(), stop.clone());
            let changes = changes.clone();
            clients.fetch_add(1, Ordering::Relaxed);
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
                    let release = std::mem::replace(&mut leased, aliases.to_vec());
                    change(live::Change::Lease {
                        acquire: leased.clone(),
                        release,
                    })
                    .is_some()
                };
                while let Ok(request) = receive(&mut conn) {
                    let result = match request {
                        Request::Info => {
                            send(&mut conn, live.info(clients.load(Ordering::Relaxed)))
                        }
                        Request::Inventory => send(&mut conn, live.inventory()),
                        Request::Status {
                            aliases,
                            after,
                            options,
                            wait,
                        } => {
                            if after.is_none() {
                                requested = options.fresh.then(time::OffsetDateTime::now_utc);
                            }
                            if !lease(&aliases) {
                                break;
                            }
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
                        Request::Shutdown => {
                            let _ = stop.send_blocking(Ok(conn));
                            break;
                        }
                    };
                    if result.is_err() {
                        break;
                    }
                }
                lease(&[]);
                clients.fetch_sub(1, Ordering::Relaxed);
            });
        }
    });
    let result = futures_lite::future::block_on(executor.run(futures_lite::future::or(
        stopped.recv(),
        async {
            resident.manage(&executor, pending, file, document).await;
            Err(async_channel::RecvError)
        },
    )))
    .map_err(io::Error::other)?;
    // Cancel SSH children before releasing the requesting client.
    drop(executor);
    result.map(drop)
}
