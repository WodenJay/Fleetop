mod cards;
mod cpu;
mod detail;
mod filters;
mod input;
mod live;
mod manage;
mod panel;
mod table;
#[cfg(test)]
mod tests;

use super::ReportFlags;
use crossterm::{
    event::{self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyModifiers},
    execute,
};
use filters::{Filters, View};
use fleetop_core::{
    daemon::{Client, Monitoring, Status, StatusOptions},
    model::Vendor,
    settings::Organization,
};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Stylize},
    text::{Line, Span},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, io, process::ExitCode, time::Duration};

fn login_color(name: &str) -> Color {
    let palette = [
        Color::LightMagenta,
        Color::LightRed,
        Color::LightBlue,
        Color::LightCyan,
        Color::Yellow,
        Color::LightGreen,
    ];
    let hash = name
        .bytes()
        .fold(0usize, |a, c| a.wrapping_mul(31).wrapping_add(c as usize));
    palette[hash % palette.len()]
}

#[derive(Clone, PartialEq, Eq, Debug, Ord, PartialOrd)]
enum Item {
    Server,
    Device(Vendor, String),
    Job(u32),
    Rule(String),
}

#[derive(Clone, PartialEq, Eq, Debug, Ord, PartialOrd)]
struct Key {
    alias: String,
    item: Item,
}
impl Key {
    fn server(alias: &str) -> Self {
        Self {
            alias: alias.into(),
            item: Item::Server,
        }
    }
}

struct Tile {
    key: Option<Key>,
    area: Rect,
    lines: Vec<Line<'static>>,
    tips: Vec<(Rect, String)>,
}
impl Tile {
    fn new(key: Key, width: u16) -> Self {
        Self {
            key: Some(key),
            area: Rect::new(0, 0, width, 1),
            lines: vec![],
            tips: vec![],
        }
    }
    fn heading(y: u16, width: u16, text: String) -> Self {
        Self {
            key: None,
            area: Rect::new(0, y, width, 1),
            lines: vec![Line::from(text).light_cyan().bold()],
            tips: vec![],
        }
    }
}

#[derive(Default, Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
struct Preferences {
    overview: bool,
    split: Option<bool>,
    column_width: Option<u16>,
    host_width: Option<u16>,
}
impl Preferences {
    fn width(&self) -> u16 {
        self.column_width.unwrap_or(38).clamp(32, 72)
    }
}

#[derive(Default)]
struct App {
    status: Option<Status>,
    bars: cards::Transition,
    org: Organization,
    view: View,
    filters: Filters,
    prefs: Preferences,
    marked: BTreeSet<String>,
    selected: Option<Key>,
    scroll: u16,
    pan: u16,
    tiles: Vec<Tile>,
    mono: bool,
    monitoring: Monitoring,
    cpu: bool,
    origin: Option<(Key, u16)>,
    anchor: Option<(Key, u16)>,
    detail: Option<Status>,
    detail_scroll: u16,
    list: Rect,
    reveal: bool,
    split: bool,
    hover: String,
    local_sort: Option<&'static str>,
    reverse: bool,
    revision: u64,
    mode_changed: bool,
    inventory: Vec<String>,
    alerts: Vec<fleetop_core::daemon::Alert>,
    panel: Option<panel::Panel>,
    pending: Option<panel::Request>,
    initial: Filters,
    hidden: bool,
    paused: bool,
    stats: bool,
    stats_scroll: u16,
    tip_index: usize,
    message: String,
    buttons: Vec<(Rect, KeyCode)>,
    quit: bool,
}

impl App {
    fn label(&self, alias: &str) -> String {
        let mark = if self.marked.contains(alias) {
            "✓ "
        } else if self.org.pinned(alias) {
            "★ "
        } else {
            ""
        };
        let hidden = if self.org.hidden.contains(alias) {
            "[hidden] "
        } else {
            ""
        };
        format!("{mark}{hidden}{}", self.org.display_name(alias))
    }

    fn draw(&mut self, f: &mut Frame) {
        self.buttons.clear();
        let area = f.area();
        let w = area.width;
        if w < 20 || area.height < 7 {
            self.panel = None;
            f.render_widget("Resize terminal", area);
            return;
        }
        let row = |y| Rect::new(0, y, w, 1);
        let Some(status) = &self.status else {
            self.panel = None;
            f.render_widget(" Fleetop · Connecting…", row(0));
            return;
        };
        let total: usize = status.servers.iter().map(|s| s.devices.len()).sum();
        let free = status
            .servers
            .iter()
            .flat_map(|s| &s.devices)
            .filter(|d| d.occupancy == fleetop_core::model::Occupancy::Free)
            .count();
        let capacity = if self.cpu && (self.view == View::Status || self.origin.is_some()) {
            let cpus = status.servers.iter().filter_map(|s| s.cpu.as_ref());
            fleetop_core::model::Cpu::usage(cpus).map_or_else(
                || "CPU —".into(),
                |(used, cores)| format!("{used:.1}/{cores} cores"),
            )
        } else {
            format!("{free}/{total} free")
        };
        f.render_widget(
            Line::from(vec![
                " Fleetop  ".light_cyan().bold(),
                format!(
                    "{}/{} online  │  {capacity}",
                    status.summary.online,
                    status.servers.len()
                )
                .light_green(),
                format!("  │  {} marked", self.marked.len()).yellow(),
            ]),
            row(0),
        );
        let active = if self.origin.is_some() {
            View::Inspect
        } else {
            self.view
        };
        let mut x = 0;
        for (i, name) in ["Status", "Inspect", "Devices", "Free", "PS"]
            .into_iter()
            .enumerate()
        {
            if !self.available(View::ALL[i]) {
                continue;
            }
            let title = if w >= 48 {
                format!(" {} {name} ", i + 1)
            } else {
                format!(" {}{} ", i + 1, &name[..1])
            };
            let rect = Rect::new(x, 1, title.len() as u16, 1);
            self.buttons
                .push((rect, KeyCode::Char(char::from(b'1' + i as u8))));
            x += rect.width;
            f.render_widget(
                if active == View::ALL[i] {
                    title.reversed().bold()
                } else {
                    title.light_blue()
                },
                rect,
            );
        }
        let mode = match (self.hidden, self.paused) {
            (false, false) => "",
            (true, true) => "PAUSED · +hidden ",
            (true, false) => "+hidden ",
            (false, true) => "PAUSED ",
        };
        let cmd = self.command(active);
        let mut command = vec![];
        detail::wrap(
            &mut command,
            Line::from(format!(" {mode}$ {cmd}")),
            w.into(),
        );
        let lines = command.len().min((area.height - 6) as usize) as u16;
        let header = 2 + lines;
        let banner = Rect::new(0, 2, w, lines);
        let clipped = command.len() > usize::from(lines);
        f.render_widget(ratatui::widgets::Paragraph::new(command), banner);
        if clipped {
            f.render_widget("… ? More".reversed(), Rect::new(w - 8, header - 1, 8, 1));
        }
        self.buttons
            .push((banner, KeyCode::Char(if clipped { '?' } else { 'f' })));
        let inspecting = self.origin.is_some();
        self.split = inspecting && self.prefs.split.unwrap_or(w >= 110) && w >= 53;
        let list_width = if !inspecting {
            w
        } else if self.split {
            (w / 4).clamp(18, 32)
        } else {
            0
        };
        self.list = Rect::new(0, header + 1, list_width, area.height - header - 3);
        let list = self.list;
        self.tiles = if inspecting {
            let mut aliases = BTreeSet::new();
            self.tiles
                .iter()
                .filter_map(|t| t.key.as_ref())
                .chain(self.selected.as_ref())
                .filter(|k| aliases.insert(k.alias.clone()))
                .enumerate()
                .map(|(i, key)| {
                    let mut tile = Tile::new(Key::server(&key.alias), list_width);
                    tile.area.y = i as u16;
                    tile.lines.push(Line::from(self.label(&key.alias)));
                    tile
                })
                .collect()
        } else if self.view == View::Status {
            self.cards(status, w)
        } else {
            let rows = self.table(status, w);
            // Follow live reordering, but don't undo an intentional scroll away.
            if !self.reveal
                && let Some(key) = &self.selected
            {
                let position = |rows: &[Tile]| {
                    rows.iter()
                        .find(|t| t.key.as_ref() == Some(key))
                        .map(|t| t.area.y)
                };
                if let Some(offset) = position(&self.tiles).and_then(|y| y.checked_sub(self.scroll))
                    && offset < list.height
                    && let Some(y) = position(&rows)
                {
                    self.scroll = y.saturating_sub(offset);
                }
            }
            rows
        };
        if !self
            .tiles
            .iter()
            .any(|t| t.key.is_some() && t.key == self.selected)
        {
            self.selected = self
                .selected
                .as_ref()
                .and_then(|k| {
                    self.tiles
                        .iter()
                        .filter_map(|t| t.key.as_ref())
                        .find(|v| v.alias == k.alias)
                        .cloned()
                })
                .or_else(|| self.tiles.iter().find_map(|t| t.key.clone()));
            self.reveal = true;
        }
        if let Some((key, _)) = &self.origin {
            let alias = &self.selected.as_ref().unwrap_or(key).alias;
            let resource = if self.cpu { "CPU" } else { "GPU" };
            f.render_widget(
                format!(
                    " Inspect · {alias}   {resource}   v Split/full   PgUp/Dn Scroll   Esc Back"
                )
                .light_cyan(),
                row(header),
            );
            let panel = Rect::new(list_width, list.y, w - list_width, list.height);
            if let Some(data) = &self.detail
                && data.servers.first().is_some_and(|s| &s.alias == alias)
            {
                let full = matches!(
                    self.filters.query(View::Inspect).jobs,
                    fleetop_core::daemon::Jobs::List {
                        full_command: true,
                        ..
                    }
                );
                let lines = detail::lines(data, panel.width, full, self.cpu);
                self.detail_scroll = self
                    .detail_scroll
                    .min(lines.len().saturating_sub(panel.height as usize) as u16);
                f.render_widget(
                    ratatui::widgets::Paragraph::new(lines).scroll((self.detail_scroll, 0)),
                    panel,
                );
            } else {
                f.render_widget(" Loading…", panel);
            }
        } else {
            let layout = match (self.cpu, self.prefs.overview) {
                (true, true) => " CPU OVERVIEW   Peak by adjacent cores",
                (true, false) => " CPU CARDS   Logical cores   ░ Low  █ High  · Unknown",
                (false, true) => " OVERVIEW   ○ Free  ◆ You  ● Others  ? Unknown",
                (false, false) => " CARDS    Device  Util  Memory  User",
            };
            if self.view == View::Status {
                f.render_widget(layout.light_cyan(), row(header));
            } else {
                let title = self.header(w);
                let width = self
                    .tiles
                    .iter()
                    .flat_map(|t| &t.lines)
                    .map(Line::width)
                    .max()
                    .unwrap_or_default()
                    .max(title.width());
                self.pan = self.pan.min((width + 2).saturating_sub(w.into()) as u16);
                f.render_widget(
                    ratatui::widgets::Paragraph::new(title).scroll((0, self.pan)),
                    row(header),
                );
            }
            if self.selected.is_none() {
                f.render_widget(" No matches · c clear filters", list);
            }
        }
        if let Some((key, offset)) = self.anchor.take()
            && let Some(t) = self.tiles.iter().find(|t| t.key.as_ref() == Some(&key))
        {
            self.scroll = t.area.y.saturating_sub(offset);
        }
        if self.reveal
            && let Some(t) = self
                .tiles
                .iter()
                .find(|t| t.key.is_some() && t.key == self.selected)
        {
            self.scroll = self
                .scroll
                .max(t.area.bottom().saturating_sub(list.height))
                .min(t.area.top());
            self.reveal = false;
        }
        let end = self
            .tiles
            .iter()
            .map(|t| t.area.bottom())
            .max()
            .unwrap_or_default();
        self.scroll = self.scroll.min(end.saturating_sub(list.height));
        for t in &self.tiles {
            if list_width == 0 {
                break;
            }
            let active = t.key.is_some() && t.key == self.selected;
            for (i, line) in t.lines.iter().enumerate() {
                let y = t.area.y + i as u16;
                if y < self.scroll || y - self.scroll >= list.height {
                    continue;
                }
                let y = list.y + (y - self.scroll);
                let x = t.area.x;
                if t.key.is_some() {
                    let marker = if active {
                        if i == 0 {
                            "▶".light_cyan()
                        } else {
                            "┃".light_cyan()
                        }
                    } else {
                        "│".dark_gray()
                    };
                    f.render_widget(marker, Rect::new(x, y, 1, 1));
                }
                let bounds = Rect::new(x + 1, y, t.area.width.saturating_sub(2), 1);
                if inspecting || self.pan == 0 {
                    f.render_widget(line, bounds);
                } else {
                    f.render_widget(
                        ratatui::widgets::Paragraph::new(line.clone()).scroll((0, self.pan)),
                        bounds,
                    );
                }
            }
        }
        let selected = self
            .tiles
            .iter()
            .find(|t| t.key.is_some() && t.key == self.selected);
        let tip = selected
            .and_then(|t| t.tips.get(self.tip_index))
            .map_or("", |(_, s)| s.as_str());
        let feedback = if !self.message.is_empty() {
            &self.message
        } else if !self.hover.is_empty() {
            &self.hover
        } else if inspecting {
            ""
        } else {
            tip
        };
        f.render_widget(feedback.yellow(), row(area.height - 2));
        let mut x = 0;
        for (label, key) in [
            (" r GPU/CPU ", KeyCode::Char('r')),
            (" Ctrl+P Commands ", KeyCode::Char(':')),
            (" / Search ", KeyCode::Char('/')),
            (" f Filters ", KeyCode::Char('f')),
            if inspecting {
                (" Esc Back ", KeyCode::Esc)
            } else if self.view == View::Status {
                (" Tab Layout ", KeyCode::Tab)
            } else {
                (" s Sort ", KeyCode::Char('s'))
            },
            (" Enter Inspect ", KeyCode::Enter),
            (" Space Mark ", KeyCode::Char(' ')),
            (" q Quit ", KeyCode::Char('q')),
            (" t Stats ", KeyCode::Char('t')),
            (" g Group ", KeyCode::Char('g')),
            (" [] Info ", KeyCode::Char(']')),
        ] {
            if key == KeyCode::Char('r')
                && (self.monitoring != Monitoring::Both
                    || !matches!(active, View::Status | View::Inspect))
            {
                continue;
            }
            if x >= w {
                break;
            }
            let rect = Rect::new(x, area.height - 1, label.len() as u16, 1);
            self.buttons.push((rect, key));
            f.render_widget(label.reversed(), rect);
            x += rect.width + 1;
        }
        if self.stats {
            self.statistics(f);
        }
        if let Some(panel) = &mut self.panel {
            panel.draw(f, self.view, self.cpu);
        }
        for cell in &mut f.buffer_mut().content {
            if self.mono {
                cell.fg = Color::Reset;
                cell.bg = Color::Reset;
            }
            if cell.symbol().contains(char::is_control) {
                cell.set_symbol(" ");
            }
        }
    }
}

pub(super) use live::run;

pub(super) const HELP: &str =
    "Open the live terminal dashboard. Starts monitoring; quitting leaves monitoring
and alerts running. Layout and column widths are remembered across sessions.

Usage: fleetop tui [OPTIONS] [ALIAS...]

Options:
  --group NAME      Select an original group; repeat for a union, no aliases
  --pinned          Limit results to pinned servers
{filter_help}
  --by-group        Open statistics with group and user summaries
  --by-user         Open statistics with group and user summaries
  --fresh           Wait for new samples on entry
  --timeout SEC     First sample deadline for --fresh (default: 15)
  --no-color        Disable colors (also set NO_COLOR)
  -h, --help        Show this guide

Keys:
  1–5               Status, Inspect, Devices, Free, PS
  r                 Switch GPU / CPU on Status and Inspect
  Tab               Switch Cards / Overview on Status
  ↑↓ / Enter / Esc  Select, inspect, go back
  v / PgUp / PgDn   Split or full detail, scroll
  [ ] / ← →         Cycle device or core details / scroll tables horizontally
  / f g             Search, edit filters, select group (Ctrl+U clears input)
  c R h             Clear filters, restore initial filters, toggle hidden hosts
  s S + -           Sort column, reverse, widen or narrow
  Space / x         Mark or unmark host / clear marks
  Ctrl+P            Commands for the selected or marked hosts
  ?                 Show the full active command
  t p q             Statistics, pause or resume, quit

Examples:
  fleetop tui --group Lab
  fleetop inspect train --tui
  fleetop free --model H100 --min-count 4 --tui";
