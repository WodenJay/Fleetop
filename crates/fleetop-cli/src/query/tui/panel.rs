use super::*;
use manage::Action;
use ratatui::widgets::{Block, Clear, Paragraph, Wrap};
use unicode_width::UnicodeWidthStr;

#[derive(Clone)]
enum Choice {
    Shortcut(KeyCode),
    Group(String),
    Action(Action),
    Rules,
}
struct Entry {
    name: String,
    command: String,
    choice: Choice,
}

pub(super) struct Request {
    pub action: Action,
    pub targets: Vec<String>,
    pub input: String,
}

enum Mode {
    Menu(Vec<Entry>),
    Search,
    Filters,
    Input(Action, &'static str),
    Confirm(Action, String),
}

pub(super) struct Panel {
    mode: Mode,
    targets: Vec<String>,
    text: String,
    index: usize,
    top: usize,
    area: Rect,
    error: String,
}

impl Panel {
    fn matches(&self) -> Vec<&Entry> {
        let Mode::Menu(entries) = &self.mode else {
            return vec![];
        };
        let search = self.text.to_lowercase();
        entries
            .iter()
            .filter(|e| {
                e.name.to_lowercase().contains(&search)
                    || e.command.to_lowercase().contains(&search)
            })
            .collect()
    }

    pub fn draw(&mut self, f: &mut Frame) {
        let area = f.area();
        let width = area.width.min(94);
        let height = area.height.min(21);
        let outer = Rect::new(
            (area.width - width) / 2,
            (area.height - height) / 2,
            width,
            height,
        );
        let title = match &self.mode {
            Mode::Menu(_) => " Commands · ↑↓ Enter · Esc ",
            Mode::Search => " Search · Enter apply · Esc ",
            Mode::Filters => " Filters · CLI arguments · Enter apply · Esc ",
            Mode::Input(_, label) => label,
            Mode::Confirm(..) => " Confirm · y apply · Esc cancel · ↑↓ scroll ",
        };
        let block = Block::bordered()
            .title(title)
            .border_style(Color::LightCyan);
        let inner = block.inner(outer);
        self.area = inner;
        let row = |i| Rect::new(inner.x, inner.y + i, inner.width, 1);
        f.render_widget(Clear, outer);
        f.render_widget(block, outer);
        let body = Rect::new(inner.x, inner.y + 1, inner.width, inner.height - 2);
        if let Mode::Confirm(_, cmd) = &self.mode {
            // Wrapping by word would collapse significant spaces in quoted values.
            let mut lines = vec![];
            for line in cmd.lines() {
                let mut row = String::new();
                for c in line.chars() {
                    if row.width() + unicode_width::UnicodeWidthChar::width(c).unwrap_or_default()
                        > usize::from(inner.width)
                    {
                        lines.push(Line::from(std::mem::take(&mut row)));
                    }
                    row.push(c);
                }
                lines.push(Line::from(row));
            }
            self.index = self
                .index
                .min(lines.len().saturating_sub(body.height as usize));
            f.render_widget(Paragraph::new(lines).scroll((self.index as u16, 0)), body);
            f.render_widget(
                " [y] Apply     [Esc] Cancel ".yellow(),
                row(inner.height - 1),
            );
            return;
        }
        let input = format!("> {}▏", self.text.replace('\n', " ↵ "));
        let offset = input.width().saturating_sub(inner.width.into()) as u16;
        f.render_widget(Paragraph::new(input).scroll((0, offset)), row(0));
        if matches!(self.mode, Mode::Menu(_)) {
            let count = (body.height / 2).max(1) as usize;
            let len = self.matches().len();
            self.index = self.index.min(len.saturating_sub(1));
            self.top = self
                .top
                .max((self.index + 1).saturating_sub(count))
                .min(self.index);
            for (i, e) in self
                .matches()
                .into_iter()
                .enumerate()
                .skip(self.top)
                .take(count)
            {
                let y = ((i - self.top) * 2) as u16 + 1;
                let name = if i == self.index {
                    format!("▶ {}", e.name).reversed()
                } else {
                    format!("  {}", e.name).bold()
                };
                f.render_widget(name, row(y));
                f.render_widget(format!("  {}", e.command).light_blue(), row(y + 1));
            }
            if len == 0 {
                f.render_widget(" No commands found", row(1));
            }
        } else {
            let hint=match &self.mode {
                Mode::Input(action,_)=>action.command(&self.targets,&self.text),
                Mode::Filters=>"Alias or --group NAME · --pinned · --search TEXT · --vendor NAME\nStatus, devices, ps: --mine or --user NAME\nDevices, free: --model NAME · Devices: --state free|taken|unknown\nFree: --min-count N --min-memory 16GiB\nPS: --all or --ignored · --sort FIELD · --full-command reveals arguments".into(),
                _=>"Match text in the current view. Empty clears search.".into()
            };
            f.render_widget(
                Paragraph::new(hint).wrap(Wrap { trim: false }).light_blue(),
                body,
            );
        }
        f.render_widget(
            if self.error.is_empty() {
                " Ctrl+U clear   ·   Esc cancel".dark_gray()
            } else {
                self.error.as_str().light_red()
            },
            row(inner.height - 1),
        );
    }

    pub fn click(&mut self, x: u16, y: u16) -> Option<KeyCode> {
        if !self.area.contains((x, y).into()) {
            return Some(KeyCode::Esc);
        }
        let y = y - self.area.y;
        match &self.mode {
            Mode::Confirm(..) if y == self.area.height - 1 => Some(if x < self.area.x + 12 {
                KeyCode::Char('y')
            } else {
                KeyCode::Esc
            }),
            Mode::Menu(_) if y > 0 && y < self.area.height - 1 => {
                let n = self.top + usize::from((y - 1) / 2);
                if n < self.matches().len() {
                    self.index = n;
                    return Some(KeyCode::Enter);
                }
                None
            }
            _ => None,
        }
    }
}

impl App {
    fn targets(&self) -> Vec<String> {
        if self.marked.is_empty() {
            self.selected.iter().map(|k| k.alias.clone()).collect()
        } else {
            self.marked.iter().cloned().collect()
        }
    }

    pub(super) fn command(&self, view: View) -> String {
        let args = if view == View::Inspect {
            let mut f = self.filters.clone();
            f.aliases = self.selected.iter().map(|k| k.alias.clone()).collect();
            f.args(view)
        } else {
            self.filters.args(view)
        };
        format!(
            "fleetop {}{}{} --tui",
            view.name(),
            if args.is_empty() { "" } else { " " },
            args
        )
    }

    pub(super) fn open(&mut self, key: char) {
        let targets = self.targets();
        let mut entries = vec![];
        let mut text = String::new();
        let mode = match key {
            '/' => {
                text = self
                    .filters
                    .options
                    .filter
                    .search
                    .clone()
                    .unwrap_or_default();
                Mode::Search
            }
            'f' => {
                text = self.filters.args(self.view);
                Mode::Filters
            }
            'g' => {
                for name in std::iter::once("").chain(self.org.groups()) {
                    let mut filters = self.filters.clone();
                    filters.aliases.clear();
                    filters.options.scope.groups = if name.is_empty() {
                        vec![]
                    } else {
                        vec![name.to_owned()]
                    };
                    entries.push(Entry {
                        name: if name.is_empty() {
                            "All groups".into()
                        } else {
                            name.into()
                        },
                        command: format!(
                            "fleetop {} {} --tui",
                            self.view.name(),
                            filters.args(self.view)
                        ),
                        choice: Choice::Group(name.to_owned()),
                    });
                }
                Mode::Menu(entries)
            }
            _ => {
                let mut action = |name: &str, action: Action, placeholder: &str| {
                    entries.push(Entry {
                        name: name.into(),
                        command: action.command(&targets, placeholder),
                        choice: Choice::Action(action),
                    })
                };
                if !targets.is_empty() {
                    action("Pin", Action::Pin, "");
                    action("Unpin", Action::Unpin, "");
                    action("Hide", Action::Hide, "");
                    action("Unhide", Action::Unhide, "");
                    action("Move to group", Action::Move, "GROUP");
                    action("Reconnect", Action::Reconnect, "");
                    action("Add alert", Action::AddAlert, "");
                    if let [alias] = targets.as_slice() {
                        action("Rename", Action::Rename, "NAME");
                        action("Edit note", Action::Note, "TEXT");
                        if let Some(k) = &self.selected
                            && &k.alias == alias
                        {
                            match &k.item {
                                Item::Job(pid) => action(
                                    &format!("Ignore command · PID {pid}"),
                                    Action::Ignore(*pid),
                                    "",
                                ),
                                Item::Rule(id) => {
                                    action("Unignore", Action::Unignore(id.clone()), "")
                                }
                                _ => (),
                            }
                        }
                    }
                }
                action("Create group", Action::CreateGroup, "NAME");
                action("Rename group", Action::RenameGroup, "OLD NEW");
                action("Remove group", Action::RemoveGroup, "NAME");
                for a in &self.alerts {
                    let state = a
                        .triggered
                        .as_ref()
                        .map_or("armed".into(), |t| format!("triggered {}", t.alias));
                    action(
                        &format!(
                            "Remove alert · {state} · {} · {}",
                            a.targets.label(),
                            a.condition.label()
                        ),
                        Action::RemoveAlert(a.id.clone()),
                        "",
                    );
                }
                entries.push(Entry {
                    name: "Ignore rules".into(),
                    command: "fleetop ps --ignored --tui".into(),
                    choice: Choice::Rules,
                });
                for (i, v) in View::ALL.into_iter().enumerate() {
                    if v == View::Inspect && self.selected.is_none() {
                        continue;
                    }
                    entries.push(Entry {
                        name: v.name().into(),
                        command: self.command(v),
                        choice: Choice::Shortcut(KeyCode::Char((b'1' + i as u8) as char)),
                    });
                }
                for (name, key, hint) in [
                    ("Search", '/', "--search TEXT"),
                    ("Edit filters", 'f', "CLI arguments"),
                    ("Group filter", 'g', "--group NAME"),
                    ("Clear filters", 'c', "fleetop tui"),
                    ("Restore initial filters", 'R', "Initial arguments"),
                    (
                        "Toggle hidden hosts",
                        'h',
                        "Temporarily include hidden aliases",
                    ),
                    ("Clear marks", 'x', "Selection"),
                    ("Statistics", 't', "fleetop status --by-user --tui"),
                    ("Sort by next column", 's', "Table sort"),
                    ("Cards / Overview", '\t', "Tab"),
                    ("Split / full", 'v', "Inspect"),
                    ("Pause / Resume", 'p', "Live updates"),
                    ("Wider columns", '+', "Display"),
                    ("Narrower columns", '-', "Display"),
                ] {
                    entries.push(Entry {
                        name: name.into(),
                        command: hint.into(),
                        choice: Choice::Shortcut(if key == '\t' {
                            KeyCode::Tab
                        } else {
                            KeyCode::Char(key)
                        }),
                    });
                }
                Mode::Menu(entries)
            }
        };
        self.panel = Some(Panel {
            mode,
            targets,
            text,
            index: 0,
            top: 0,
            area: Rect::default(),
            error: String::new(),
        });
    }

    fn apply_edit(&mut self, p: &Panel) -> Result<(), String> {
        let mut filters = self.filters.clone();
        if matches!(p.mode, Mode::Search) {
            filters.options.filter.search = (!p.text.trim().is_empty()).then(|| p.text.clone());
        } else {
            filters.edit(self.view, &p.text)?;
            let mut errors = vec![];
            crate::hosts::validate_groups(&filters.options.scope.groups, &self.org, &mut errors);
            if let Some(e) = errors.pop() {
                return Err(e.message);
            }
            if let Some(a) = filters
                .aliases
                .iter()
                .find(|a| !self.inventory.contains(*a))
            {
                return Err(format!("Unknown alias: {a}"));
            }
        }
        self.filters = filters;
        self.change(self.view);
        Ok(())
    }

    pub(super) fn dialog(&mut self, key: KeyCode) {
        use KeyCode::*;
        let mut p = self.panel.take().unwrap();
        match key {
            Esc => return,
            Down => p.index = p.index.saturating_add(1),
            Up => p.index = p.index.saturating_sub(1),
            Char('y') if matches!(p.mode, Mode::Confirm(..)) => {
                if let Mode::Confirm(action, _) = p.mode {
                    self.pending = Some(Request {
                        action,
                        targets: p.targets,
                        input: p.text,
                    });
                }
                return;
            }
            _ if matches!(p.mode, Mode::Confirm(..)) => (),
            Enter => {
                let action = match &p.mode {
                    Mode::Search | Mode::Filters => {
                        match self.apply_edit(&p) {
                            Ok(()) => return,
                            Err(e) => p.error = e,
                        }
                        self.panel = Some(p);
                        return;
                    }
                    Mode::Menu(_) => {
                        let Some(entry) = p.matches().get(p.index).map(|e| e.choice.clone()) else {
                            self.panel = Some(p);
                            return;
                        };
                        match entry {
                            Choice::Shortcut(k) => {
                                self.press(k);
                                return;
                            }
                            Choice::Group(name) => {
                                self.filters.aliases.clear();
                                self.filters.options.scope.groups =
                                    if name.is_empty() { vec![] } else { vec![name] };
                                self.change(self.view);
                                return;
                            }
                            Choice::Rules => {
                                self.filters.options.jobs = fleetop_core::daemon::Jobs::Rules {
                                    full_command: false,
                                };
                                self.filters.sort = None;
                                self.change(View::Ps);
                                return;
                            }
                            Choice::Action(a) => {
                                p.text.clear();
                                let title = match &a {
                                    Action::Rename => {
                                        let alias = &p.targets[0];
                                        let name = self.org.display_name(alias);
                                        if name != alias {
                                            p.text = name.into();
                                        }
                                        Some(" Display name · empty clears ")
                                    }
                                    Action::Note => {
                                        if let Some(note) = self.org.note(&p.targets[0]) {
                                            p.text = note.text.clone();
                                        }
                                        Some(" Note · empty clears ")
                                    }
                                    Action::Move => Some(" Move to group · name "),
                                    Action::CreateGroup => Some(" Create group · name "),
                                    Action::RenameGroup => {
                                        Some(" Rename group · OLD NEW · quote spaces ")
                                    }
                                    Action::RemoveGroup => Some(" Remove group · name "),
                                    Action::AddAlert => Some(
                                        " Alert · --vendor --model --min-count --min-memory · --group replaces selection ",
                                    ),
                                    _ => None,
                                };
                                if let Some(title) = title {
                                    p.mode = Mode::Input(a, title);
                                    p.index = 0;
                                    self.panel = Some(p);
                                    return;
                                }
                                a
                            }
                        }
                    }
                    Mode::Input(a, _) => a.clone(),
                    Mode::Confirm(..) => unreachable!(),
                };
                match action.preview(&p.targets, &p.text) {
                    Ok(mut cmd) => {
                        if matches!(action, Action::RemoveGroup | Action::RenameGroup) {
                            let name = if matches!(action, Action::RemoveGroup) {
                                p.text.clone()
                            } else {
                                shlex::split(&p.text).unwrap()[0].clone()
                            };
                            let affected = self
                                .inventory
                                .iter()
                                .filter(|a| self.org.original_group(a) == name)
                                .cloned()
                                .collect::<Vec<_>>();
                            cmd.push_str(&format!("\nAffected hosts: {}", affected.join(", ")));
                        }
                        match &action {
                            Action::Hide=>cmd.push_str("\nHiding permanently removes these hosts from fixed waiting alerts. Empty alerts are canceled."),
                            Action::RemoveGroup=>cmd.push_str("\nRemoving this group cancels its waiting alerts."),
                            Action::Ignore(_)=>cmd.push_str("\nIgnores the login and exact command on this host, including future matches."),
                            Action::RemoveAlert(id)=>if let Some(a)=self.alerts.iter().find(|a|&a.id==id){
                                cmd.push_str(&format!("\n{} · {}",a.targets.label(),a.condition.label()));
                            }
                            _=>()
                        }
                        p.mode = Mode::Confirm(action, cmd);
                        p.index = 0;
                    }
                    Err(e) => p.error = e.to_string(),
                }
            }
            _ => {
                match key {
                    Backspace => {
                        p.text.pop();
                    }
                    Delete => p.text.clear(),
                    Char(c) if !c.is_control() => p.text.push(c),
                    _ => (),
                }
                p.index = 0;
                p.error.clear();
            }
        }
        self.panel = Some(p);
    }
}
