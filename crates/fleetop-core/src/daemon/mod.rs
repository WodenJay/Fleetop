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
pub use live::{Device, Server, State, Status, StatusOptions};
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
        send(&mut client.0, Request::Inventory)?;
        receive(&mut client.0)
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

pub struct Subscription<'a> {
    client: &'a mut Client,
    aliases: Vec<String>,
    after: Option<u64>,
    options: StatusOptions,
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
                options: self.options,
                wait,
            },
        )?;
        let (revision, status) = receive(&mut self.client.0)?;
        self.after = Some(revision);
        Ok(status)
    }
}

pub fn entry() {
    if env::args_os().nth(1).as_deref() == Some(ENTRY.as_ref()) {
        process::exit(if serve().is_ok() { 0 } else { 1 });
    }
}

fn serve() -> io::Result<()> {
    let mut listener = endpoint(home().as_deref())?.listen()?;
    let (aliases, settings) = crate::inventory::current()?;
    let executor = async_executor::LocalExecutor::new();
    let live = live::Live::start(&executor, aliases, settings);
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
            clients.fetch_add(1, Ordering::Relaxed);
            thread::spawn(move || {
                let mut conn = BufReader::new(stream);
                // A watch must not reuse a pre-request sample after its initial timeout.
                let mut requested = None;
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
                            let frame = if wait {
                                live.status(&aliases, after, requested, options.timeout)
                            } else {
                                live.refresh(&aliases, requested)
                            };
                            send(&mut conn, frame)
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
                clients.fetch_sub(1, Ordering::Relaxed);
            });
        }
    });
    let result =
        futures_lite::future::block_on(executor.run(stopped.recv())).map_err(io::Error::other)?;
    // Cancel SSH children before releasing the requesting client.
    drop(executor);
    result.map(drop)
}
