use super::*;
use crossterm::event::{KeyEventKind, MouseButton, MouseEventKind};
use fleetop_core::{
    daemon::Alert,
    settings::{self, SettingsFile},
};
use std::{
    sync::mpsc::{self, Receiver},
    thread,
    time::Instant,
};

pub(super) struct Query {
    pub aliases: Vec<String>,
    pub options: StatusOptions,
}

#[derive(Default)]
pub(super) struct ListFeed {
    revision: u64,
    has_result: bool,
}

impl ListFeed {
    fn refresh(&mut self) {
        self.revision += 1;
    }

    fn replace(&mut self) {
        self.refresh();
        self.has_result = false;
    }

    fn admit(&mut self, held: bool) -> bool {
        if held && self.has_result {
            return false;
        }
        self.has_result = true;
        true
    }
}

struct Metadata {
    inventory: Vec<String>,
    org: Organization,
    alerts: Vec<Alert>,
}

struct Reading {
    status: Status,
    metadata: Option<Metadata>,
}

// Dropping the receiver releases this view's lease. A slow first sample or
// reconnect must never block terminal cleanup or navigation.
fn monitor(query: Query) -> Receiver<io::Result<Reading>> {
    let (tx, rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let run = || -> io::Result<()> {
            let mut client = Client::connect()?.ok_or(io::ErrorKind::NotConnected)?;
            let metadata = !query.options.inspect;
            let wait = query.options.fresh;
            let mut feed = client.subscribe(query.aliases).with_options(query.options);
            let mut next = Instant::now();
            let mut status = if wait {
                feed.next_status()?
            } else {
                feed.refresh()?
            };
            loop {
                let update = if metadata && Instant::now() >= next {
                    let (inventory, org) = Client::inventory()?;
                    next = Instant::now() + Duration::from_secs(4);
                    Some(Metadata {
                        inventory,
                        org,
                        alerts: Client::alerts()?,
                    })
                } else {
                    None
                };
                if tx
                    .send(Ok(Reading {
                        status,
                        metadata: update,
                    }))
                    .is_err()
                {
                    return Ok(());
                }
                thread::sleep(Duration::from_millis(800));
                status = feed.refresh()?;
            }
        };
        if let Err(e) = run() {
            let _ = tx.send(Err(e));
        }
    });
    rx
}

impl App {
    fn list_aliases<'a>(
        &'a self,
        inventory: &'a [String],
        org: &'a Organization,
    ) -> impl Iterator<Item = &'a String> {
        let expand = self.hidden && self.filters.aliases.is_empty();
        let aliases = if expand {
            inventory
        } else {
            &self.filters.aliases
        };
        aliases
            .iter()
            .filter(move |a| !expand || self.filters.options.scope.matches(org, a))
    }

    pub(super) fn subscription(&mut self) -> Query {
        self.filters.options.scope.bind(&self.org);
        let aliases = self
            .list_aliases(&self.inventory, &self.org)
            .cloned()
            .collect();
        let mut options = self.active_filters(self.view).query(self.view);
        if self.feed.revision != 0 {
            options.fresh = false;
        }
        Query { aliases, options }
    }

    fn update_inventory(&mut self, inventory: Vec<String>, org: Organization) {
        if self
            .list_aliases(&self.inventory, &self.org)
            .ne(self.list_aliases(&inventory, &org))
        {
            self.feed.refresh();
        }
        self.filters.options.scope.bind(&org);
        self.inventory = inventory;
        self.org = org;
    }

    pub(super) fn detail_subscription(&self, alias: &str) -> Query {
        let mut options = self.active_filters(View::Inspect).query(View::Inspect);
        options.fresh &=
            self.feed.revision == 0 && self.filters.options.inspect && self.status.is_none();
        Query {
            aliases: vec![alias.to_owned()],
            options,
        }
    }

    fn event(&mut self, event: Event) -> bool {
        match event {
            Event::Key(k) if k.kind != KeyEventKind::Release => {
                if k.modifiers.contains(KeyModifiers::CONTROL) {
                    match k.code {
                        KeyCode::Char('c') => return true,
                        KeyCode::Char('p') if self.panel.is_none() => {
                            self.press(KeyCode::Char(':'))
                        }
                        KeyCode::Char('u') if self.panel.is_some() => self.press(KeyCode::Delete),
                        _ => (),
                    }
                } else if k.code == KeyCode::Char('q') && self.panel.is_none() {
                    return true;
                } else if k.kind != KeyEventKind::Repeat
                    || !matches!(k.code, KeyCode::Enter | KeyCode::Char('y'))
                {
                    self.press(k.code);
                }
            }
            Event::Mouse(m) => match m.kind {
                MouseEventKind::Down(MouseButton::Left) => self.click(m.column, m.row),
                MouseEventKind::Down(MouseButton::Right) if self.panel.is_none() => {
                    self.point(m.column, m.row, true);
                    self.press(KeyCode::Char(':'));
                }
                MouseEventKind::Moved if self.panel.is_none() => self.point(m.column, m.row, false),
                MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                    let down = m.kind == MouseEventKind::ScrollDown;
                    if self.panel.is_some() || self.stats {
                        self.press(if down { KeyCode::Down } else { KeyCode::Up });
                    } else if self.origin.is_some() && m.column >= self.list.width {
                        self.detail_scroll =
                            self.detail_scroll
                                .saturating_add_signed(if down { 3 } else { -3 });
                    } else if self.origin.is_some() {
                        self.press(if down { KeyCode::Down } else { KeyCode::Up });
                    } else {
                        self.scroll = self.scroll.saturating_add_signed(if down { 3 } else { -3 });
                        self.hover.clear();
                    }
                }
                _ => (),
            },
            Event::Resize(..) => self.reveal = true,
            _ => (),
        }
        false
    }

    pub(super) fn replace_list(&mut self) {
        self.status = None;
        // Inspect navigates the aliases of the list it was opened from.
        if self.origin.is_none() {
            self.tiles.clear();
        }
        self.feed.replace();
    }

    pub(super) fn receive_list(&mut self, next: Status, busy: bool) -> bool {
        if next.monitoring() != self.monitoring {
            self.monitoring = next.monitoring();
            if !self.available(self.view) {
                self.view = View::Status;
                self.pan = 0;
                self.local_sort = None;
                self.reverse = false;
            }
            if self.monitoring != Monitoring::Both {
                self.cpu = !self.monitoring.gpu();
            }
            if !self.monitoring.cpu() {
                for filters in [&mut self.filters, &mut self.initial] {
                    if filters.sort.as_deref() == Some("cpu") {
                        filters.sort = None;
                    }
                }
            }
            self.detail = None;
            self.panel = self.panel.take().filter(|p| p.keep_edit(self.monitoring));
            self.hover.clear();
            self.tip_index = 0;
            self.detail_scroll = 0;
            self.reveal = true;
            // The mode announcement came from the old query. Also admit the
            // first result with the new query's filters, even while paused.
            self.feed.replace();
        } else if !self.feed.admit(self.paused || self.panel.is_some() || busy) {
            return false;
        }
        self.show_list(next, Instant::now());
        true
    }

    fn interact(&mut self, terminal: &mut ratatui::DefaultTerminal) -> io::Result<()> {
        let mut revision = self.feed.revision;
        let mut list = monitor(self.subscription());
        let mut detail = None;
        let mut target = None;
        let (send, done) = mpsc::channel();
        let mut busy = false;
        let mut dirty = true;
        loop {
            if revision != self.feed.revision {
                revision = self.feed.revision;
                list = monitor(self.subscription());
                dirty = true;
            }
            let alias = self
                .origin
                .as_ref()
                .and(self.selected.as_ref())
                .map(|k| k.alias.clone());
            if alias != target {
                self.detail = None;
                target = alias;
                detail = target
                    .as_ref()
                    .map(|a| monitor(self.detail_subscription(a)));
            }
            if let Ok(frame) = list.try_recv() {
                let frame = frame?;
                if let Some(meta) = frame.metadata {
                    self.update_inventory(meta.inventory, meta.org);
                    self.alerts = meta.alerts;
                }
                dirty |= self.receive_list(frame.status, busy);
            }
            if let Some(rx) = &detail
                && let Ok(frame) = rx.try_recv()
            {
                let frame = frame?;
                if frame.status.monitoring() == self.monitoring
                    && (self.detail.is_none() || (!self.paused && self.panel.is_none()))
                {
                    self.detail = Some(frame.status);
                    dirty = true;
                }
            }
            if let Some(r) = self.pending.take() {
                if busy {
                    self.message = "Wait for the previous command".into();
                } else {
                    busy = true;
                    self.message = "Applying…".into();
                    let reply = send.clone();
                    thread::spawn(move || {
                        let _ = reply.send(r.action.apply(&r.targets, &r.input));
                    });
                }
            }
            if let Ok(result) = done.try_recv() {
                busy = false;
                if result.is_ok() {
                    self.marked.clear();
                }
                self.message = result.unwrap_or_else(|e| match e.kind() {
                    io::ErrorKind::InvalidInput | io::ErrorKind::Other
                        if e.raw_os_error().is_none() =>
                    {
                        e.to_string()
                    }
                    io::ErrorKind::PermissionDenied => {
                        "Permission denied. Check access to Fleetop settings.".into()
                    }
                    _ => "Command failed. Check the connection and try again.".into(),
                });
                self.feed.refresh();
                dirty = true;
            }
            dirty |= self.tick(Instant::now());
            if dirty {
                terminal.draw(|f| self.draw(f))?;
                dirty = false;
            }
            if event::poll(Duration::from_millis(45))? {
                if self.event(event::read()?) || self.quit {
                    return Ok(());
                }
                dirty = true;
            }
        }
    }
}

struct Screen;
impl Drop for Screen {
    fn drop(&mut self) {
        let _ = execute!(io::stdout(), DisableMouseCapture);
        ratatui::restore();
    }
}

pub(in crate::query) fn run(
    command: &str,
    aliases: Vec<String>,
    mut query: StatusOptions,
    flags: &ReportFlags,
    no_color: bool,
    monitoring: Monitoring,
) -> io::Result<ExitCode> {
    let mut client = Client::start()?;
    client.bind_scope(&mut query.scope)?;
    let initial = Filters {
        aliases,
        options: query,
        sort: flags.ps.sort.clone(),
    };
    let view = View::ALL
        .into_iter()
        .find(|v| v.name() == command)
        .unwrap_or_default();
    let (mut file, prefs) = SettingsFile::open::<Preferences>(
        &settings::path()
            .ok_or(io::ErrorKind::NotFound)?
            .with_file_name("tui.json"),
    )?;
    let previous = prefs.clone();
    let mut app = App {
        monitoring,
        cpu: !monitoring.gpu(),
        filters: initial.clone(),
        initial,
        prefs,
        mono: no_color || std::env::var_os("NO_COLOR").is_some(),
        stats: flags.by_user || flags.by_group,
        ..Default::default()
    };
    if view == View::Inspect {
        app.selected = Some(Key::server(&app.filters.aliases[0]));
        app.inspect();
    } else if app.available(view) {
        app.view = view;
        app.reveal = true;
    }
    {
        let _screen = Screen;
        let mut terminal = ratatui::try_init()?;
        execute!(io::stdout(), EnableMouseCapture)?;
        app.interact(&mut terminal)?;
    }
    if previous != app.prefs {
        file.save(&app.prefs)?;
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleetop_core::settings::PINNED;

    #[test]
    fn hidden_list_follows_group_membership_across_a_rename() {
        let inventory = vec![String::from("train"), String::from("eval")];
        let mut org = Organization::default();
        org.register(inventory.iter().map(String::as_str));
        org.new_group_for("train", "Lab").unwrap();
        org.hidden.insert("eval".into());
        let mut app = App {
            hidden: true,
            inventory: inventory.clone(),
            org: org.clone(),
            ..Default::default()
        };
        app.filters.select_group("Lab");
        assert_eq!(app.subscription().aliases, ["train"]);

        app.feed.admit(false);
        app.paused = true;
        org.move_to_group("Lab", &["eval".into()]).unwrap();
        app.update_inventory(inventory.clone(), org.clone());
        assert_eq!(app.feed.revision, 1);
        assert_eq!(app.subscription().aliases, ["train", "eval"]);
        assert!(!app.feed.admit(app.paused));

        org.rename_group("Lab", "Research").unwrap();
        org.create_group("Lab").unwrap();
        app.update_inventory(inventory.clone(), org.clone());
        assert_eq!(app.feed.revision, 1);
        assert_eq!(app.subscription().aliases, ["train", "eval"]);
        assert_eq!(app.subscription().options.scope.groups, ["Research"]);

        org.move_to_group("Lab", &["eval".into()]).unwrap();
        app.update_inventory(inventory, org);
        assert_eq!(app.feed.revision, 2);
        assert_eq!(app.subscription().aliases, ["train"]);
        app.filters.select_group("Lab");
        assert_eq!(app.subscription().aliases, ["eval"]);
    }

    #[test]
    fn hidden_pinned_list_refreshes_only_when_its_targets_change() {
        let inventory = vec![String::from("train")];
        let mut app = App {
            hidden: true,
            inventory: inventory.clone(),
            ..Default::default()
        };
        app.filters.options.scope.pinned = true;
        assert!(app.subscription().aliases.is_empty());
        let mut org = Organization::default();
        org.place("train", PINNED, None);
        app.update_inventory(inventory, org.clone());
        assert_eq!(app.feed.revision, 1);
        assert_eq!(app.subscription().aliases, ["train"]);
        org.rename("train", "Demo");
        app.update_inventory(vec!["train".into(), "eval".into()], org.clone());
        assert_eq!(app.feed.revision, 1);

        app.filters.aliases = vec!["train".into()];
        org.unpin("train");
        app.update_inventory(vec!["train".into()], org);
        assert_eq!(app.feed.revision, 1);
        assert_eq!(app.subscription().aliases, ["train"]);
    }
}
