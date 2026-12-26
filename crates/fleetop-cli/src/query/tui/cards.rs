use super::*;
use fleetop_core::{
    daemon::{Device, DeviceDetails, Server, State},
    model::{Memory, Occupancy},
    settings::{PINNED, UNREACHABLE},
};
use ratatui::style::Stylize;
use std::{collections::BTreeMap, time::Instant};

#[derive(Default)]
pub(super) struct Transition {
    from: BTreeMap<Key, u64>,
    started: Option<Instant>,
    progress: f64,
}

fn readings(s: &Status) -> impl Iterator<Item = (Key, &Memory)> {
    s.servers.iter().flat_map(|s| {
        std::iter::once((Key::server(&s.alias), &s.memory)).chain(s.devices.iter().map(|d| {
            (
                Key {
                    alias: s.alias.clone(),
                    item: Item::Device(d.vendor, d.id.clone()),
                },
                &d.memory,
            )
        }))
    })
}

impl App {
    pub(super) fn update(&mut self, next: Status, now: Instant) {
        if self.monitoring != next.monitoring() {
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
            self.revision += 1;
        }
        self.bars = Transition::default();
        if let Some(last) = &self.status {
            let prior: BTreeMap<_, _> = readings(last).collect();
            for (key, m) in readings(&next) {
                if let Some(old) = prior.get(&key)
                    && old.total_mib == m.total_mib
                    && let (Some(start), Some(end)) = (old.used_mib, m.used_mib)
                    && start != end
                {
                    self.bars.from.insert(key, start);
                    self.bars.started = Some(now);
                }
            }
        }
        self.status = Some(next);
    }

    pub(super) fn tick(&mut self, now: Instant) -> bool {
        let Some(start) = self.bars.started else {
            return false;
        };
        self.bars.progress = (now.duration_since(start).as_secs_f64() / 0.20).min(1.);
        if self.bars.progress >= 1. {
            self.bars = Transition::default();
        }
        true
    }

    pub(super) fn gauge(&self, alias: &str, device: Option<&Device>, memory: &Memory) -> Memory {
        let mut result = memory.clone();
        if self.bars.started.is_some() {
            let key = Key {
                alias: alias.into(),
                item: device.map_or(Item::Server, |d| Item::Device(d.vendor, d.id.clone())),
            };
            if let Some(&start) = self.bars.from.get(&key)
                && let Some(end) = memory.used_mib
            {
                result.used_mib = Some(
                    (start as f64 + (end as f64 - start as f64) * self.bars.progress).round()
                        as u64,
                );
            }
        }
        result
    }
}
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub(super) fn fit(s: &str, width: usize) -> String {
    let mut left = width;
    let mut out = String::new();
    for c in s.chars() {
        let n = c.width().unwrap_or(0);
        if n > left {
            break;
        }
        left -= n;
        out.push(c);
    }
    out.push_str(&" ".repeat(left));
    out
}

pub(super) fn memory(m: &Memory) -> String {
    let gib = |n: Option<u64>| {
        n.map_or_else(
            || "—".into(),
            |v| {
                if v > 0 && v < 1024 {
                    "<1".into()
                } else {
                    format!("{:.0}", v as f64 / 1024.)
                }
            },
        )
    };
    format!("{}/{}G", gib(m.used_mib), gib(m.total_mib))
}

fn ratio(used: u64, total: u64, n: usize) -> usize {
    ((used.min(total) as f64 / total as f64) * n as f64).round() as usize
}

pub(super) fn bar(m: &Memory, details: Option<&DeviceDetails>, n: usize) -> Vec<Span<'static>> {
    let (Some(used), Some(total)) = (m.used_mib, m.total_mib.filter(|n| *n > 0)) else {
        return vec!["·".repeat(n).dark_gray()];
    };
    let mut spans = vec![];
    let filled = ratio(used, total, n);
    let mut sum = 0u64;
    let mut start = 0;
    if let Some(users) = details.and_then(|d| d.users.as_ref()) {
        for (user, data) in users {
            sum = sum.saturating_add(data.memory_mib.unwrap_or_default());
            let end = ratio(sum, total, n).min(filled);
            if end > start {
                spans.push("█".repeat(end - start).fg(login_color(user)));
            }
            start = end;
        }
    }
    spans.push("█".repeat(filled - start).fg(if details.is_some() {
        Color::Gray
    } else {
        Color::LightBlue
    }));
    spans.push("░".repeat(n - filled).dark_gray());
    spans
}

pub(super) fn owner(
    d: &Device,
    details: Option<&DeviceDetails>,
    me: Option<&str>,
) -> (String, Color) {
    match d.occupancy {
        Occupancy::Unknown => ("unknown".into(), Color::Gray),
        Occupancy::Free => ("free".into(), Color::LightGreen),
        Occupancy::Taken => {
            let users = details.and_then(|v| v.users.as_ref());
            let first = users.and_then(|v| v.keys().next()).map(String::as_str);
            let name = if d.mine {
                "You"
            } else {
                first.unwrap_or("taken")
            };
            let extra = if users.is_some_and(|u| u.len() > 1)
                || details.is_some_and(|v| !v.users_complete)
            {
                "+"
            } else {
                ""
            };
            (
                format!("{name}{extra}"),
                if d.mine {
                    me.map_or(Color::LightBlue, login_color)
                } else {
                    first.map_or(Color::Yellow, login_color)
                },
            )
        }
    }
}

fn device_line(
    d: &Device,
    gauge: &Memory,
    details: Option<&DeviceDetails>,
    me: Option<&str>,
    width: usize,
    qualified: bool,
) -> Vec<Span<'static>> {
    let id = if qualified {
        d.vendor.device_label(&d.id)
    } else {
        d.id.clone()
    };
    let util = d
        .utilization_percent
        .map_or_else(|| "—".into(), |n| format!("{n}%"));
    let (user, color) = owner(d, details, me);
    let mem = memory(&d.memory);
    let left = format!(" {id} {util:>4} ");
    let right = format!(" {mem:>8} ");
    let available = width.saturating_sub(left.width() + right.width());
    let n = available.saturating_sub(8).min(14);
    let mut spans = vec![left.into()];
    if available >= 5 {
        spans.extend(bar(gauge, details, n));
        spans.push(right.into());
    }
    spans.push(
        fit(
            &user,
            if available >= 5 {
                available - n
            } else {
                width.saturating_sub(spans[0].width())
            },
        )
        .fg(color),
    );
    spans
}

pub(super) fn health(s: &Server) -> String {
    match s.state {
        State::Online if s.error.is_none() => format!("{}/{} free", free(s), s.devices.len()),
        State::Online => "waiting".into(),
        State::Connecting => "connecting".into(),
        State::NeverSampled => "no sample".into(),
        State::Stale => "stale".into(),
        State::Unreachable => if s.stale {
            "offline · stale"
        } else {
            "offline"
        }
        .into(),
    }
}

fn free(s: &Server) -> usize {
    s.devices
        .iter()
        .filter(|d| d.occupancy == Occupancy::Free)
        .count()
}

fn card(app: &App, status: &Status, s: &Server, width: u16, wide: bool) -> Tile {
    let model = s
        .devices
        .first()
        .filter(|_| app.monitoring.gpu())
        .map_or_else(String::new, |d| {
            if s.devices
                .iter()
                .all(|v| v.model == d.model && v.vendor == d.vendor)
            {
                format!(" {}×{}", s.devices.len(), d.model)
            } else {
                format!(" {} mixed", s.devices.len())
            }
        });
    if app.cpu {
        return cpu::card(app, s, width, model, status.ssh_user(&s.alias));
    }
    let mut tile = Tile::new(Key::server(&s.alias), width);
    let w = usize::from(width.saturating_sub(2));
    let title = app.label(&s.alias);
    let state = health(s);
    let space = w.saturating_sub(state.width() + 1);
    let color = if s.error.is_some() {
        Color::LightRed
    } else if free(s) > 0 {
        Color::LightGreen
    } else {
        Color::Gray
    };
    tile.lines.push(Line::from(vec![
        fit(&format!("{title}{model}"), space).bold(),
        " ".into(),
        state.fg(color),
    ]));
    if let Some(e) = &s.error {
        tile.lines.push(Line::from(e.clone()).light_red());
        return tile;
    }
    let me = status.ssh_user(&s.alias);
    let details = status.device_details(&s.alias);
    let mut dots = vec![];
    let per_line = (w / 2).max(1);
    for (i, d) in s.devices.iter().enumerate() {
        let (name, _) = owner(d, details.get(i), me);
        let tip = format!(
            "{} · {} {} · {} · {} · {}",
            s.alias,
            d.vendor.device_label(&d.id),
            d.model,
            d.utilization_percent
                .map_or_else(|| "—".into(), |n| format!("{n}%")),
            memory(&d.memory),
            name
        );
        if app.prefs.overview {
            let dot = match d.occupancy {
                Occupancy::Free => "○ ".light_green(),
                Occupancy::Unknown => "? ".gray(),
                Occupancy::Taken if d.mine => "◆ ".light_blue(),
                Occupancy::Taken => "● ".yellow(),
            };
            tile.tips.push((
                Rect::new((i % per_line * 2) as u16, 1 + (i / per_line) as u16, 2, 1),
                tip,
            ));
            dots.push(dot);
            if dots.len() == per_line {
                tile.lines.push(Line::from(std::mem::take(&mut dots)));
            }
        } else {
            let (x, y, len) = if wide {
                ((i / 4) * (w / 2), i % 4, w / 2)
            } else {
                (0, i, w)
            };
            tile.tips
                .push((Rect::new(x as u16, y as u16 + 2, len as u16, 1), tip));
        }
    }
    if app.prefs.overview {
        if !dots.is_empty() {
            tile.lines.push(Line::from(dots));
        }
    } else {
        let cpu = s
            .cpu_percent
            .map_or_else(|| "—".into(), |n| format!("{n}%"));
        let ram = match (s.memory.used_mib, s.memory.total_mib) {
            (Some(v), Some(n)) if n > 0 => format!("{}%", ratio(v, n, 100)),
            _ => "—".into(),
        };
        let label = if app.monitoring.cpu() {
            format!(" CPU {cpu:>4}  RAM ")
        } else {
            " RAM ".into()
        };
        let mut system = vec![
            fit(
                app.org.original_group(&s.alias),
                w.saturating_sub(12 + label.width()),
            )
            .dark_gray(),
            label.into(),
        ];
        system.extend(bar(&app.gauge(&s.alias, None, &s.memory), None, 6));
        system.push(format!(" {ram}").into());
        tile.lines.push(Line::from(system));
        let qualified = s
            .devices
            .iter()
            .any(|d| d.vendor != fleetop_core::model::Vendor::Nvidia);
        let rows = if wide { 4 } else { s.devices.len() };
        for i in 0..rows {
            let mut spans = vec![];
            for j in (i..s.devices.len()).step_by(rows) {
                let d = &s.devices[j];
                spans.extend(device_line(
                    d,
                    &app.gauge(&s.alias, Some(d), &d.memory),
                    details.get(j),
                    me,
                    if wide { w / 2 } else { w },
                    qualified,
                ));
            }
            tile.lines.push(Line::from(spans));
        }
    }
    if s.devices.is_empty() {
        tile.lines
            .push(Line::from("No device readings").dark_gray());
    }
    if partial(s) {
        tile.lines
            .push(Line::from("! Partial data · Enter for details").yellow());
    }
    tile
}

pub(super) fn partial(s: &Server) -> bool {
    s.diagnostics
        .iter()
        .any(|d| d.code.is_failure() || d.code == fleetop_core::model::Cause::Incomplete)
}

impl App {
    pub(super) fn cards(&self, status: &Status, width: u16) -> Vec<Tile> {
        let overview = self.prefs.overview;
        let group = |s: &Server| {
            if matches!(s.state, State::Unreachable) {
                UNREACHABLE
            } else if self.org.pinned(&s.alias) {
                PINNED
            } else {
                self.org.original_group(&s.alias)
            }
        };
        let mut servers: Vec<_> = status.servers.iter().collect();
        let order: Vec<_> = self.org.orders().collect();
        servers.sort_by_key(|s| {
            let g = group(s);
            let index = order
                .iter()
                .position(|(n, _)| *n == g)
                .unwrap_or(order.len());
            let slot = order
                .get(index)
                .and_then(|(_, aliases)| aliases.iter().position(|a| a == &s.alias));
            (index, slot)
        });
        let cols = (width / if overview { 27 } else { self.prefs.width() }).max(1);
        let mut tiles = vec![];
        let mut col = 0;
        let mut y = 0u16;
        let mut bottom = 0;
        let mut last = None;
        for s in &servers {
            let g = group(s);
            if overview && last != Some(g) {
                let members: Vec<_> = servers.iter().filter(|s| group(s) == g).collect();
                let total: usize = members.iter().map(|s| s.devices.len()).sum();
                let available: usize = members.iter().map(|s| free(s)).sum();
                let mine = members
                    .iter()
                    .flat_map(|s| &s.devices)
                    .filter(|d| d.mine)
                    .count();
                let mut heading = format!(" {g} · {} hosts", members.len());
                if !self.cpu {
                    heading.push_str(&format!(" · {available}/{total} free · {mine} yours"));
                }
                tiles.push(Tile::heading(bottom, width, heading));
                last = Some(g);
                bottom += 1;
                y = bottom;
                col = 0;
            }
            let wide = !overview && !self.cpu && s.devices.len() == 8 && cols >= 2;
            let span = if wide { 2 } else { 1 };
            if col + span > cols {
                col = 0;
                y = bottom;
            }
            let edge = |i: u16| (u32::from(i) * u32::from(width) / u32::from(cols)) as u16;
            let mut t = card(self, status, s, edge(col + span) - edge(col), wide);
            t.area.x = edge(col);
            t.area.y = y;
            t.area.height = t.lines.len() as u16;
            bottom = bottom.max(t.area.bottom() + 1);
            tiles.push(t);
            col += span;
        }
        tiles
    }
}

impl App {
    pub(super) fn statistics(&mut self, f: &mut Frame) {
        use ratatui::widgets::{Block, Clear, Paragraph};
        let Some(s) = &self.status else {
            return;
        };
        let area = f.area();
        let block = Block::bordered()
            .title(" Statistics · ↑↓ scroll · Esc close ")
            .border_style(Color::LightCyan);
        let inner = block.inner(area);
        let mut rows = vec![Line::from("Fleet").bold()];
        if !self.monitoring.gpu() {
            rows.push(
                format!(
                    "{} online · {} unreachable",
                    s.summary.online, s.summary.unreachable
                )
                .into(),
            );
        }
        for (vendor, c) in s.summary.vendors.iter().filter(|_| self.monitoring.gpu()) {
            rows.push(
                format!(
                    "{} · {}/{} free · {} yours",
                    vendor.label(),
                    c.free,
                    c.devices,
                    c.mine
                )
                .into(),
            );
        }
        rows.push(Line::from("Groups").bold());
        for (name, group) in &s.groups {
            rows.push(
                format!(
                    "{name} · {} online · {} unreachable",
                    group.online, group.unreachable
                )
                .into(),
            );
            for (vendor, c) in group.vendors.iter().filter(|_| self.monitoring.gpu()) {
                rows.push(
                    format!(
                        "  {} · {}/{} free · {} yours",
                        vendor.label(),
                        c.free,
                        c.devices,
                        c.mine
                    )
                    .into(),
                );
            }
        }
        if self.monitoring.gpu() {
            rows.push(Line::from("Users").bold());
            for (user, u) in &s.users {
                let mem = u.memory_mib.map_or_else(
                    || "—".into(),
                    |m| format!("{m}{} MiB", if u.memory_complete { "" } else { "+" }),
                );
                rows.push(
                    Line::from(format!(
                        "{user} · {} hosts · {} devices · {} jobs · {mem}",
                        u.servers, u.devices, u.processes
                    ))
                    .fg(login_color(user)),
                );
            }
        }
        self.stats_scroll = self
            .stats_scroll
            .min(rows.len().saturating_sub(inner.height as usize) as u16);
        f.render_widget(Clear, area);
        f.render_widget(
            Paragraph::new(rows)
                .block(block)
                .scroll((self.stats_scroll, 0)),
            area,
        );
    }
}
