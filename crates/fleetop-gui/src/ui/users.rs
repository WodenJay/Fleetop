use super::{Fleetop, Snapshot, detail, dot, dp, palette, row};
use crate::settings::Layout;
use fleetop_core::users::{Usage, summarize};
use gpui_kit::{prelude::*, *};
use std::collections::HashSet;

#[derive(Default, Copy, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
enum Column {
    #[default]
    Name,
    Servers,
    Devices,
    Processes,
    Memory,
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct Users {
    selected: Option<String>,
    column: Column,
    descending: bool,
}

struct UserRow {
    name: String,
    usage: Usage,
    mine: bool,
    expanded: bool,
}

impl UserRow {
    fn memory(&self) -> String {
        match self.usage.memory_mib {
            None => "Unknown".into(),
            Some(n) if !self.usage.memory_complete => format!("{n} partial"),
            Some(n) => n.to_string(),
        }
    }
}

impl Users {
    fn sort(&mut self, column: Column) {
        self.descending = if self.column == column {
            !self.descending
        } else {
            column != Column::Name
        };
        self.column = column;
    }

    fn rows<'a>(
        &self,
        hosts: impl Iterator<Item = &'a Snapshot>,
        search: &str,
        layout: &Layout,
    ) -> Vec<UserRow> {
        let hosts: Vec<_> = hosts.filter(|h| h.live()).collect();
        let search = search.trim().to_lowercase();
        let contains = |text: &str| text.to_lowercase().contains(&search);
        let mut logins = HashSet::new();
        let mut matches = HashSet::new();
        for host in &hosts {
            if host.gpus_used_by_login() > 0 {
                logins.insert(&host.ssh_user);
            }
            if search.is_empty() {
                continue;
            }
            let server = contains(&host.alias) || contains(layout.display_name(&host.alias));
            for gpu in &host.gpus {
                if server
                    || contains(&gpu.model)
                    || contains(&gpu.id.vendor.device_label(&gpu.index))
                {
                    matches.extend(gpu.allocations.iter().map(|a| &a.user));
                }
            }
            for job in host.processes.iter().flatten() {
                if job.command_text().is_some_and(contains) {
                    matches.extend(job.user.as_ref());
                }
            }
        }
        let mut rows = Vec::new();
        for (name, usage) in summarize(hosts.into_iter()) {
            let mine = logins.contains(&name);
            if !search.is_empty()
                && !contains(&name)
                && !(search == "you" && mine)
                && !matches.contains(&name)
            {
                continue;
            }
            rows.push(UserRow {
                expanded: self.selected.as_ref() == Some(&name),
                name,
                usage,
                mine,
            });
        }
        rows.sort_by(|a, b| {
            let order = match self.column {
                Column::Name => a.name.cmp(&b.name),
                Column::Servers => a.usage.servers.cmp(&b.usage.servers),
                Column::Devices => a.usage.devices.cmp(&b.usage.devices),
                Column::Processes => a.usage.processes.cmp(&b.usage.processes),
                Column::Memory => a.usage.memory_mib.cmp(&b.usage.memory_mib),
            };
            if self.descending {
                order.reverse()
            } else {
                order
            }
        });
        rows
    }
}

impl Fleetop {
    pub(super) fn user_table(&self, width: f32, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let rows = self.users.rows(
            self.sessions.hosts(),
            &self.search.read(cx).value(),
            &self.layout,
        );
        let narrow = width < 580.;
        let width = width.max(380.);
        let columns = [
            (Column::Name, "User", 0.27),
            (
                Column::Servers,
                if narrow { "Hosts" } else { "Servers" },
                0.14,
            ),
            (
                Column::Devices,
                if narrow { "Devices" } else { "Accelerators" },
                0.17,
            ),
            (
                Column::Processes,
                if narrow { "Jobs" } else { "Processes" },
                0.13,
            ),
            (Column::Memory, "Memory (MiB)", 0.29),
        ];
        let cell = |index: usize| div().w(dp(width * columns[index].2)).flex_shrink_0();
        let header = row()
            .h(dp(30.))
            .text_color(rgb(p.muted))
            .text_size(dp(11.))
            .children(columns.into_iter().enumerate().map(|(i, (col, label, _))| {
                let arrow = if self.users.column != col {
                    ""
                } else if self.users.descending {
                    " ↓"
                } else {
                    " ↑"
                };
                cell(i)
                    .id(("sort-user", i))
                    .cursor_pointer()
                    .hover(move |s| s.text_color(rgb(p.text)))
                    .child(format!("{label}{arrow}"))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.users.sort(col);
                        cx.notify();
                    }))
            }));
        let mut table = div()
            .w(dp(width))
            .child(header)
            .when(rows.is_empty(), |d| d.child("No matching active users"));
        for user in rows {
            let name = user.name.clone();
            let tint = if user.mine {
                p.mine
            } else {
                self.motion.users.color(&name, "", p)
            };
            let summary = row()
                .id(SharedString::from(format!("usage-{name}")))
                .min_h(dp(36.))
                .border_t_1()
                .border_color(rgb(p.line))
                .cursor_pointer()
                .when(user.expanded, |s| s.bg(rgb(p.highlight)))
                .hover(move |s| s.bg(rgb(p.raised)))
                .child(
                    cell(0)
                        .flex()
                        .items_center()
                        .gap(dp(5.))
                        .text_color(rgb(tint))
                        .child(if user.expanded { "▾" } else { "▸" })
                        .child(dot(tint))
                        .child(div().truncate().child(if user.mine {
                            format!("{name} · You")
                        } else {
                            name.clone()
                        })),
                )
                .child(cell(1).child(user.usage.servers.to_string()))
                .child(cell(2).child(user.usage.devices.to_string()))
                .child(cell(3).child(user.usage.processes.to_string()))
                .child(cell(4).child(user.memory()))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.users.selected =
                        (app.users.selected.as_ref() != Some(&name)).then(|| name.clone());
                    cx.notify();
                }));
            table = table.child(summary);
            if user.expanded {
                table = table.child(self.user_jobs(&user.name, p));
            }
        }
        table
    }

    fn user_jobs(&self, name: &str, p: super::Colors) -> Div {
        let mut jobs = div().px(dp(14.)).pb(dp(12.)).text_size(dp(12.));
        for host in self.sessions.hosts().filter(|h| h.live()) {
            let mut devices = host
                .gpus
                .iter()
                .filter(|gpu| gpu.allocations.iter().any(|a| a.user == name))
                .peekable();
            if devices.peek().is_none() {
                continue;
            }
            let display = self.layout.display_name(&host.alias);
            let title = if display == host.alias {
                host.alias.clone()
            } else {
                format!("{display} · {}", host.alias)
            };
            jobs = jobs.child(div().mt(dp(10.)).font_weight(FontWeight::BOLD).child(title));
            for gpu in devices {
                let label = gpu.id.vendor.device_label(&gpu.index);
                let mut device = row()
                    .flex_wrap()
                    .gap(dp(8.))
                    .py(dp(5.))
                    .child(format!("{label} · {}", gpu.model));
                for owner in &gpu.allocations {
                    let age = host
                        .oldest_runtime_secs(&gpu.id, &owner.user)
                        .map(detail::duration)
                        .unwrap_or_else(|| "—".into());
                    device = device.child(
                        row()
                            .gap(dp(4.))
                            .child(detail::user(&owner.user, host, &self.motion.users, p))
                            .child(format!(
                                "{} · oldest {age}",
                                super::metrics::allocation(owner.mib)
                            )),
                    );
                }
                jobs = jobs.child(device);
            }
            for job in host
                .processes
                .iter()
                .flatten()
                .filter(|job| job.user.as_deref() == Some(name))
            {
                let devices = job
                    .devices
                    .iter()
                    .map(|d| {
                        format!(
                            "{}: {}",
                            d.id.vendor.device_label(&d.index),
                            super::metrics::allocation(d.mib)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                jobs = jobs.child(div().text_color(rgb(p.secondary)).child(format!(
                    "PID {} · {devices} · {}",
                    job.pid,
                    job.command_text().unwrap_or("Command unavailable")
                )));
            }
        }
        jobs
    }
}

#[cfg(test)]
mod tests {
    use super::{Column, Layout, Users};

    #[test]
    fn device_search_tracks_ignore_changes_without_counting_other_devices() {
        let mut host = crate::monitor::sample_frame(
            b"@fleetop:gpu
0,T4,90,300,16000
1,H100,90,500,81920
@fleetop:gpu-status 0
@fleetop:process
gpu 0
gpu 1
job 0 1 300
job 1 2 500
ps 1 lee 1 30
ps 2 sam 1 20
args 1 123 736c65657000
@fleetop:end
",
        );
        let users = Users::default();
        let matching = |host: &crate::model::Snapshot| {
            users.rows([host].into_iter(), "t4", &Layout::default())
        };
        assert_eq!(matching(&host).len(), 1);
        let rule = crate::settings::IgnoreRule::from_process(&host.processes.as_ref().unwrap()[0])
            .unwrap();
        host.apply_rules(&[rule]);
        assert!(matching(&host).is_empty());
        host.apply_rules(&[]);
        assert_eq!(matching(&host)[0].name, "lee");
    }

    #[test]
    fn live_rows_follow_login_not_rank_after_a_disconnect() {
        let shared = crate::monitor::sample_frame(
            b"@fleetop:gpu
0,T4,90,500,16000
@fleetop:gpu-status 0
@fleetop:process
gpu 0
job 0 1 300
job 0 2 100
job 0 3 -
ps 1 lee 1 30
ps 2 lee 1 20
ps 3 sam 2 10
@fleetop:system
users lee sam jo
@fleetop:end
",
        );
        let mut other = crate::monitor::sample_frame(
            b"@fleetop:gpu
0,T4,90,500,16000
@fleetop:gpu-status 0
@fleetop:process
gpu 0
job 0 1 500
ps 1 sam 1 20
@fleetop:end
",
        );
        other.alias = "eval".into();
        let mut users = Users::default();
        users.sort(Column::Memory);
        users.selected = Some("sam".into());
        let layout = Layout::default();
        let rows = users.rows([&shared, &other].into_iter(), "", &layout);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].name, "sam");
        assert_eq!(rows[0].memory(), "500 partial");
        assert_eq!(rows[0].usage.servers, 2);
        assert!(rows[0].expanded);
        other.fail("offline".into());
        let rows = users.rows([&shared, &other].into_iter(), "", &layout);
        assert_eq!(rows[0].name, "lee");
        assert_eq!(rows[0].usage.processes, 2);
        assert_eq!(rows[0].usage.devices, 1);
        assert_eq!(rows[1].memory(), "Unknown");
        assert!(rows[1].expanded);
        assert_eq!(users.rows([&shared].into_iter(), " SAM ", &layout).len(), 1);
        assert_eq!(
            users.rows([&shared].into_iter(), "you", &layout)[0].name,
            "lee"
        );
    }
}
