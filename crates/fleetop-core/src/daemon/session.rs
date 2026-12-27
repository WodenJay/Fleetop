use super::{
    Component, Connection, Request, Status, StatusOptions, autostart,
    live::{Change, Live, Pending},
    mark_stopped, protocol, receive, send, shortcut, startup_lock, tray, update,
};
use std::{
    io::{self, Write},
    thread,
    time::Instant,
};
use time::OffsetDateTime;

// An alias removed from SSH is dropped from the live lease, but stays in
// this request so subsequent frames can still report it as removed.
pub(super) struct Scope {
    pub client: thread::ThreadId,
    pub aliases: Vec<String>,
    pub requested: Option<OffsetDateTime>,
}

pub(super) struct Session {
    changes: async_channel::Sender<Pending>,
    activity: update::Activity,
    scope: Scope,
    recording: bool,
}

impl Session {
    pub fn new(changes: async_channel::Sender<Pending>, activity: update::Activity) -> Self {
        Self {
            changes,
            activity,
            scope: Scope {
                client: thread::current().id(),
                aliases: Vec::new(),
                requested: None,
            },
            recording: false,
        }
    }

    fn change(&self, change: Change) -> io::Result<Result<u64, String>> {
        let (reply, result) = async_channel::bounded(1);
        self.changes
            .send_blocking((change, reply))
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
        result
            .recv_blocking()
            .map_err(|_| io::ErrorKind::BrokenPipe.into())
    }

    fn lease(&mut self, aliases: Vec<String>) -> io::Result<()> {
        if self.scope.aliases != aliases {
            self.change(Change::Lease {
                client: self.scope.client,
                aliases: aliases.clone(),
            })?
            .map_err(io::Error::other)?;
            self.scope.aliases = aliases;
        }
        Ok(())
    }

    fn release(&mut self) -> io::Result<()> {
        self.scope.requested = None;
        self.lease(Vec::new())
    }

    fn status(
        &mut self,
        conn: &mut Connection,
        live: &Live,
        aliases: Vec<String>,
        after: Option<u64>,
        mut options: StatusOptions,
        wait: bool,
    ) -> io::Result<()> {
        let started = Instant::now();
        if after.is_none() {
            // Keep the original freshness cutoff even after the first wait times out.
            self.scope.requested = options.fresh.then(OffsetDateTime::now_utc);
            self.change(Change::Discover)?.map_err(io::Error::other)?;
        }
        self.lease(aliases)?;
        options.timeout = options.timeout.saturating_sub(started.elapsed());
        let frame = if wait {
            // Probe the pipe so a killed reader releases hidden aliases before the first sample.
            live.status(&self.scope, after, &options, || {
                send(conn, None::<(u64, Status)>)
            })?
        } else {
            live.refresh(&self.scope, &options)
        };
        send(conn, Some(frame))
    }

    pub fn run(
        mut self,
        mut conn: Connection,
        live: &std::sync::Arc<Live>,
        updates: &update::Updates,
        stop: &async_channel::Sender<io::Result<Connection>>,
    ) -> io::Result<()> {
        let mut viewer = None;
        while let Ok(request) = receive(&mut conn) {
            // Reading the counter must not resume the very streams it measures.
            if !matches!(request, Request::NetworkUsage) {
                viewer.get_or_insert_with(|| live.viewing());
            }
            self.activity.streaming(match &request {
                Request::Dashboard(_) => Some(Component::Gui),
                Request::Status { options, .. } if options.watch => Some(Component::Cli),
                _ => None,
            });
            match request {
                Request::Shortcuts => {
                    shortcut::subscribe(conn);
                    break;
                }
                Request::RecordShortcut(start) => {
                    let change = (start != self.recording).then_some(start);
                    self.recording = start;
                    send(&mut conn, shortcut::recording(change))
                }
                #[cfg(debug_assertions)]
                Request::SimulateShortcut(pressed) => {
                    shortcut::simulate(pressed);
                    send(&mut conn, ())
                }
                Request::ShowGui => send(&mut conn, tray::show().map_err(|e| e.to_string())),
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
                        let fields = [(component.preference().to_owned(), serde_json::json!(mode))]
                            .into_iter()
                            .collect();
                        if let Err(error) = self.change(Change::Preferences(fields))? {
                            send(&mut conn, update::Status::failed(error))?;
                            continue;
                        }
                    }
                    send(&mut conn, updates.request(component, action))
                }
                Request::Info => send(&mut conn, protocol::hello(live.info(updates.clients()))),
                Request::Alerts => send(&mut conn, live.alerts()),
                Request::EditAlert(edit) => send(
                    &mut conn,
                    live.edit_alert(edit)
                        .map_err(|e| (e.kind() == io::ErrorKind::InvalidInput, e.to_string())),
                ),
                Request::Inventory => {
                    self.change(Change::Discover)?.map_err(io::Error::other)?;
                    send(&mut conn, live.inventory())
                }
                Request::Status {
                    aliases,
                    after,
                    options,
                    wait,
                } => self.status(&mut conn, live, aliases, after, options, wait),
                Request::Dashboard(after) => send(&mut conn, live.dashboard(after)),
                Request::NetworkUsage => send(&mut conn, live.network_usage()),
                Request::Release => self.release(),
                Request::Reconnect { aliases, wait } => {
                    send(&mut conn, live.reconnect(&aliases, wait))
                }
                Request::Change(edit) => send(&mut conn, self.change(edit)?),
                Request::Install(work) => {
                    let granted = updates.authorize(&work);
                    if send(&mut conn, granted).is_err() || !granted {
                        if granted {
                            updates.release();
                        }
                        break;
                    }
                    let _ = stop.send_blocking(Ok(conn));
                    break;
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
            }?;
        }
        Ok(())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.recording {
            shortcut::recording(Some(false));
        }
        let _ = self.release();
    }
}
