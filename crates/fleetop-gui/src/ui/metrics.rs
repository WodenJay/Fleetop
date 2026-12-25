use super::{Colors, dp, row, theme::USER_COLORS};
use crate::model::{Memory, Snapshot};
use gpui_kit::{prelude::*, *};
use std::collections::{BTreeSet, HashMap};

pub(super) fn percent(value: Option<u8>) -> String {
    value.map_or_else(|| "—".into(), |n| format!("{n}%"))
}

pub(super) fn memory(memory: &Memory) -> String {
    let gib = |mib: Option<u64>| match mib {
        None => "—".into(),
        Some(n) if n.is_multiple_of(1024) => (n / 1024).to_string(),
        Some(n) => format!("{:.1}", n as f64 / 1024.),
    };
    let used = memory.used_mib;
    let total = memory.total_mib;
    if total.is_some_and(|n| n < 1024) {
        let mib = |n: Option<u64>| n.map_or_else(|| "—".into(), |n| n.to_string());
        format!("{}/{} MiB", mib(used), mib(total))
    } else if matches!(used, Some(1..1024)) {
        format!("{}/{} GiB", allocation(used), gib(total))
    } else {
        format!("{}/{} GiB", gib(used), gib(total))
    }
}

pub(super) fn allocation(mib: Option<u64>) -> String {
    match mib {
        None => "—".into(),
        Some(n) if n < 1024 => format!("{n} MiB"),
        Some(n) => format!("{:.1} GiB", n as f64 / 1024.),
    }
}

pub(super) fn track(height: f32, p: Colors) -> Div {
    row()
        .h(dp(height))
        .rounded_full()
        .overflow_hidden()
        .bg(rgb(p.line))
}

pub(super) fn segment(fraction: f32, color: u32) -> Div {
    div()
        .h_full()
        .w(relative(fraction.clamp(0., 1.)))
        .bg(rgb(color))
}

pub(super) fn ram_bar(ram: &Memory, height: f32, p: Colors) -> Div {
    track(height, p).when_some(ram.used_mib.zip(ram.total_mib), |bar, (used, total)| {
        bar.child(segment(used as f32 / total.max(1) as f32, p.secondary))
    })
}

/// Palette slots for every user in the fleet, so one user has one color on
/// every server. A user keeps the first slot they get until Fleetop restarts,
/// even after leaving, so a color never moves to someone else.
#[derive(Default)]
pub(crate) struct UserColors(HashMap<String, usize>);

impl UserColors {
    pub(super) fn observe<'a>(&mut self, hosts: impl IntoIterator<Item = &'a Snapshot>) {
        let users: BTreeSet<&str> = hosts
            .into_iter()
            .flat_map(|host| {
                host.gpus
                    .iter()
                    .flat_map(|gpu| &gpu.allocations)
                    .map(|a| a.user.as_str())
                    .chain(host.logged_in.iter().flatten().map(String::as_str))
                    .chain(host.cpu.top.iter().map(|(name, _)| name.as_str()))
                    .chain(
                        host.processes
                            .iter()
                            .flatten()
                            .filter_map(|j| j.user.as_deref()),
                    )
                    .filter(|name| *name != host.ssh_user)
            })
            .collect();
        for name in users {
            if !self.0.contains_key(name) {
                self.0.insert(name.to_owned(), self.0.len());
            }
        }
    }

    pub(super) fn color(&self, user: &str, login: &str, p: Colors) -> u32 {
        if user == login {
            return p.mine;
        }
        self.0
            .get(user)
            .map_or(p.muted, |&slot| p.users[slot % USER_COLORS])
    }
}

impl super::motion::GpuDisplay<'_> {
    pub(super) fn tint(&self, p: Colors) -> u32 {
        if self.mine {
            return p.mine;
        }
        self.owners.first().map_or(p.muted, |a| {
            self.users.color(&a.user, &self.host.ssh_user, p)
        })
    }
}

pub(super) fn memory_segment(
    fraction: f32,
    name: Option<&str>,
    login: &str,
    users: &UserColors,
    p: Colors,
) -> Div {
    let tint = name.map_or(p.muted, |name| users.color(name, login, p));
    // The border sits inside the width, so the bar still adds up to the total memory.
    segment(fraction, tint)
        .border_l(px(1.))
        .border_color(rgb(p.line))
        .when(name == Some(login), |bar| {
            bar.child(
                div()
                    .size_full()
                    .bg(pattern_slash(rgba(p.panel << 8 | 0x70), 2.5, 5.)),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::UserColors;
    use crate::settings::Appearance;

    #[test]
    fn users_keep_their_colors_while_others_come_and_go() {
        let p = Appearance::ALL[0].palette();
        let host = |users: &[&str]| crate::model::Snapshot {
            ssh_user: "me".into(),
            logged_in: Some(users.iter().map(|u| u.to_string()).collect()),
            ..Default::default()
        };
        let mut users = UserColors::default();
        users.observe(&[host(&["mike", "me"])]);
        let mike = users.color("mike", "me", p);
        let crowd: Vec<String> = (0..20).map(|i| format!("user{i}")).collect();
        let crowd: Vec<&str> = crowd.iter().map(String::as_str).collect();
        users.observe(&[host(&crowd), host(&["alice"])]);
        users.observe(&[host(&["mike"])]);
        assert_eq!(users.color("mike", "me", p), mike);
        let colors: Vec<u32> = crowd
            .iter()
            .chain(&["alice", "mike"])
            .map(|u| users.color(u, "me", p))
            .collect();
        for (i, color) in colors.iter().enumerate() {
            assert!(!colors[..i].contains(color), "color {i} repeats");
        }
        assert_eq!(users.color("me", "me", p), p.mine);
    }
}
