use super::super::ps;
use super::*;
use cards::{bar, fit, memory, owner};
use fleetop_core::daemon::{Jobs, RuleStatus};

impl App {
    pub(super) fn columns(&self, w: u16) -> Vec<(&'static str, u16)> {
        let host = self
            .prefs
            .host_width
            .unwrap_or(17)
            .clamp(9, 40)
            .min((w / 4).max(6));
        let text = w.saturating_sub(host);
        if self.rules() {
            vec![
                ("host", host),
                ("rule", 15),
                ("user", 13),
                ("state", 13),
                ("command", text.saturating_sub(41).max(12)),
            ]
        } else if self.view == View::Ps {
            let mut columns = vec![
                ("host", host),
                ("pid", 8),
                ("user", 13),
                ("device", 13),
                ("memory", 10),
            ];
            if self.monitoring.cpu() {
                columns.push(("cpu", 7));
            }
            columns.push(("runtime", 10));
            let used = columns.iter().map(|(_, n)| n).sum();
            columns.push(("command", w.saturating_sub(used).max(15)));
            columns
        } else {
            vec![
                ("host", host),
                ("model", (text / 5).clamp(9, 26)),
                ("device", 12),
                ("util", 7),
                ("memory", (text / 3).clamp(12, 29)),
                ("user", 16),
            ]
        }
    }

    pub(super) fn rules(&self) -> bool {
        self.view == View::Ps && matches!(self.filters.options.jobs, Jobs::Rules { .. })
    }

    pub(super) fn sort_key(&self) -> Option<&str> {
        if self.view == View::Ps && !self.rules() {
            self.filters.sort.as_deref().or(self.local_sort)
        } else {
            self.local_sort
        }
    }

    pub(super) fn sort_column(&mut self, name: &'static str) {
        self.reverse = self.sort_key() == Some(name) && !self.reverse;
        if self.view == View::Ps && !self.rules() {
            self.filters.sort = (name != "host").then(|| name.to_owned());
            self.local_sort = (name == "host").then_some(name);
        } else {
            self.local_sort = Some(name);
        }
        self.reveal = true;
    }

    pub(super) fn header(&self, w: u16) -> Line<'static> {
        let mut spans = vec![" ".into()];
        for (name, n) in self.columns(w) {
            let label = name.to_uppercase();
            spans.push(if self.sort_key() == Some(name) {
                let desc = matches!(name, "util" | "memory" | "cpu" | "runtime") != self.reverse;
                fit(
                    &format!("{label}{}", if desc { "↓" } else { "↑" }),
                    n.into(),
                )
                .yellow()
            } else {
                fit(&label, n.into()).light_cyan()
            });
        }
        Line::from(spans)
    }

    pub(super) fn table(&self, status: &Status, w: u16) -> Vec<Tile> {
        let columns = self.columns(w);
        let col = |i: usize| usize::from(columns[i].1);
        let mut rows = vec![];
        let mut add = |alias: &str, item: Item, mut cells: Vec<Span<'static>>| {
            let mut t = Tile::new(
                Key {
                    alias: alias.to_owned(),
                    item,
                },
                w,
            );
            t.area.y = rows.len() as u16;
            let mut spans = vec![fit(&self.label(alias), col(0)).bold()];
            spans.append(&mut cells);
            let line = Line::from(spans);
            t.tips.push((
                Rect::new(0, 0, w, 1),
                format!(
                    "{alias} · {}",
                    line.to_string()
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                ),
            ));
            t.lines.push(line);
            rows.push(t);
        };
        let order = |ord: std::cmp::Ordering| if self.reverse { ord.reverse() } else { ord };
        if self.rules() {
            let mut rules: Vec<_> = status.servers.iter().flat_map(|s| &s.rules).collect();
            let label = |s| match s {
                RuleStatus::Running => "running",
                RuleStatus::NotRunning => "not running",
                RuleStatus::Unknown => "unknown",
            };
            rules.sort_by(|a, b| {
                order(match self.sort_key() {
                    Some("rule") => a.id.cmp(&b.id),
                    Some("user") => a.user.cmp(&b.user),
                    Some("state") => label(a.status).cmp(label(b.status)),
                    Some("command") => a.program.cmp(&b.program),
                    _ => a.alias.cmp(&b.alias),
                })
            });
            for r in rules {
                add(
                    &r.alias,
                    Item::Rule(r.id.clone()),
                    vec![
                        fit(&r.id, col(1)).into(),
                        fit(&r.user, col(2)).fg(login_color(&r.user)),
                        fit(label(r.status), col(3)).into(),
                        r.command.as_ref().unwrap_or(&r.program).clone().into(),
                    ],
                );
            }
        } else if self.view == View::Ps {
            let mut jobs: Vec<_> = status
                .servers
                .iter()
                .flat_map(|s| s.jobs.iter().flatten().map(|j| (&s.alias, j)))
                .collect();
            jobs.sort_by(|(left, a), (right, b)| {
                order(if self.sort_key() == Some("host") {
                    left.cmp(right)
                } else {
                    ps::compare(a, b, self.filters.sort.as_deref()).then_with(|| left.cmp(right))
                })
            });
            for (alias, j) in jobs {
                let user = j.user.as_deref().unwrap_or("—");
                let name = if Some(user) == status.ssh_user(alias) {
                    format!("You/{user}")
                } else {
                    user.to_string()
                };
                let devices = j
                    .devices
                    .iter()
                    .map(|d| d.vendor.device_label(&d.id))
                    .collect::<Vec<_>>()
                    .join(",");
                let cmd = j.command.as_deref().or(j.program.as_deref()).unwrap_or("—");
                let mut cells = vec![
                    fit(&j.pid.to_string(), col(1)).into(),
                    fit(&name, col(2)).fg(login_color(user)),
                    fit(&devices, col(3)).into(),
                    fit(
                        &j.memory_mib.map_or_else(|| "—".into(), |n| format!("{n}M")),
                        col(4),
                    )
                    .into(),
                ];
                if self.monitoring.cpu() {
                    cells.push(
                        fit(
                            &j.cpu_percent
                                .map_or_else(|| "—".into(), |n| format!("{n:.0}%")),
                            col(5),
                        )
                        .into(),
                    );
                }
                cells.push(
                    fit(
                        &j.runtime_seconds
                            .map_or_else(|| "—".into(), |n| format!("{n}s")),
                        col(cells.len() + 1),
                    )
                    .into(),
                );
                cells.push(
                    format!(
                        "{}{cmd}",
                        if j.ignored == Some(true) {
                            "[ignored] "
                        } else {
                            ""
                        }
                    )
                    .into(),
                );
                add(alias, Item::Job(j.pid), cells);
            }
        } else {
            let mut devices: Vec<_> = status
                .devices()
                .map(|(s, d, info)| (s, d, info, owner(d, Some(info), status.ssh_user(&s.alias))))
                .collect();
            if let Some(sort) = self.sort_key() {
                devices.sort_by(|(s, a, _, u), (t, b, _, v)| {
                    order(match sort {
                        "model" => a.model.cmp(&b.model),
                        "device" => (a.vendor, a.id.parse::<u32>().ok(), &a.id).cmp(&(
                            b.vendor,
                            b.id.parse().ok(),
                            &b.id,
                        )),
                        "util" => b.utilization_percent.cmp(&a.utilization_percent),
                        "memory" => b.memory.used_mib.cmp(&a.memory.used_mib),
                        "user" => u.0.cmp(&v.0),
                        _ => s.alias.cmp(&t.alias),
                    })
                });
            }
            for (s, d, info, (user, color)) in devices {
                let mut cells = vec![
                    fit(&d.model, col(1)).into(),
                    fit(&d.vendor.device_label(&d.id), col(2)).into(),
                    fit(
                        &d.utilization_percent
                            .map_or_else(|| "—".into(), |n| format!("{n}%")),
                        col(3),
                    )
                    .into(),
                ];
                cells.extend(bar(
                    &self.gauge(&s.alias, Some(d), &d.memory),
                    Some(info),
                    col(4) - 11,
                ));
                cells.push(fit(&format!(" {}", memory(&d.memory)), 11).into());
                cells.push(user.fg(color));
                add(&s.alias, Item::Device(d.vendor, d.id.clone()), cells);
            }
        }
        // Keep a marked batch in place while still painting fresh readings.
        if !self.marked.is_empty() && !self.tiles.is_empty() {
            let order: std::collections::BTreeMap<_, _> = self
                .tiles
                .iter()
                .enumerate()
                .filter_map(|(i, t)| Some((t.key.as_ref()?, i)))
                .collect();
            rows.sort_by_key(|row| {
                row.key
                    .as_ref()
                    .and_then(|k| order.get(k))
                    .copied()
                    .unwrap_or(usize::MAX)
            });
            for (y, row) in rows.iter_mut().enumerate() {
                row.area.y = y as u16;
            }
        }
        for s in &status.servers {
            if s.error.is_some() || cards::partial(s) {
                rows.push(Tile::heading(
                    rows.len() as u16,
                    w,
                    format!(
                        "! {} · {}",
                        s.alias,
                        s.error.as_deref().unwrap_or("Partial data")
                    ),
                ));
            }
        }
        rows
    }
}
