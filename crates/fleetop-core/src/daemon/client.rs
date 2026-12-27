use super::*;
use std::time::{Duration, Instant};

pub struct Client {
    pub(super) conn: Connection,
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

    pub fn monitoring() -> io::Result<Monitoring> {
        if let Some(mut client) = Self::connect()? {
            return Ok(client.settings()?.1.monitoring());
        }
        Ok(crate::inventory::current::<Settings>()?.1.monitoring())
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
        let mut document = document::Document::open(fields)?;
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
            crate::inventory::current::<Settings>()?;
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

    pub fn network_usage() -> io::Result<NetworkUsage> {
        // This standalone query must be the first request: Info starts a viewer.
        let Some(mut client) = Self::attach(&endpoint(home().as_deref())?, None)? else {
            return Ok(usage::open()?.1);
        };
        send(&mut client.conn, Request::NetworkUsage)?;
        receive::<Option<NetworkUsage>>(&mut client.conn)?
            .ok_or_else(|| io::Error::other("Network usage unavailable."))
    }

    pub fn reset_network_usage(&mut self) -> io::Result<()> {
        self.change(live::Change::ResetNetworkUsage).map(|_| ())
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
            document::Document::open(serde_json::from_value(serde_json::to_value(layout)?)?)?;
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
        let mut document = document::Document::open(fields)?;
        document.merge_preferences(serde_json::from_value(serde_json::to_value(layout)?)?)?;
        file.save(&document)
    }

    pub fn alerts() -> io::Result<Vec<Alert>> {
        if let Some(mut client) = Self::connect()? {
            send(&mut client.conn, Request::Alerts)?;
            return receive(&mut client.conn);
        }
        let (_, _, fields) = crate::inventory::open()?;
        Ok(document::Document::open(fields)?.alerts)
    }

    pub fn remove_alert(id: &str) -> io::Result<()> {
        let _guard = startup_lock()?;
        if let Some(mut client) = Self::connect()? {
            return client.edit_alert(AlertEdit::Remove(id.into())).map(drop);
        }
        let (_, mut file, fields) = crate::inventory::open()?;
        let mut document = document::Document::open(fields)?;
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
        crate::inventory::current::<Settings>()?;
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

    pub(super) fn finish(mut self, request: Request) -> io::Result<()> {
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
