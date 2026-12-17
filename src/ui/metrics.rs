use super::{Colors, dp, row, theme::USER_COLORS};
use crate::model::{Memory, Snapshot};
use gpui_kit::{prelude::*, *};
use std::collections::{BTreeSet, HashMap};

pub(super) fn percent(value: Option<u8>) -> String {
    value.map_or_else(|| "—".into(), |n| format!("{n}%"))
}

pub(super) fn memory(memory: &Memory) -> String {
    let gb =
        |mib: Option<u64>| mib.map_or_else(|| "—".into(), |n| format!("{:.0}", n as f64 / 1024.));
    format!("{}/{} GB", gb(memory.used_mib), gb(memory.total_mib))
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
/// every host. Each user takes their hashed slot, or the next free one when
/// someone sorted earlier holds it. Slots repeat only past the palette size.
#[derive(Default)]
pub(crate) struct UserColors(HashMap<String, usize>);

impl UserColors {
    pub(super) fn new<'a>(hosts: impl IntoIterator<Item = &'a Snapshot>) -> Self {
        let users: BTreeSet<&str> = hosts
            .into_iter()
            .flat_map(|host| {
                host.gpus
                    .iter()
                    .flat_map(|gpu| gpu.allocations.iter().flatten())
                    .map(|a| a.user.as_str())
                    .chain(host.logged_in.iter().flatten().map(String::as_str))
                    .chain(
                        host.processes
                            .iter()
                            .flatten()
                            .filter_map(|j| j.user.as_deref()),
                    )
                    .filter(|name| *name != host.ssh_user)
            })
            .collect();
        let mut taken = [false; USER_COLORS];
        let slots = users
            .into_iter()
            .map(|name| {
                let start = home(name);
                let slot = (start..start + USER_COLORS)
                    .map(|i| i % USER_COLORS)
                    .find(|&i| !taken[i])
                    .unwrap_or(start);
                taken[slot] = true;
                (name.to_owned(), slot)
            })
            .collect();
        Self(slots)
    }

    pub(super) fn color(&self, user: &str, login: &str, p: Colors) -> u32 {
        if user == login {
            return p.mine;
        }
        p.users[self.0.get(user).copied().unwrap_or_else(|| home(user))]
    }
}

fn home(name: &str) -> usize {
    name.bytes()
        .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b.into())) as usize
        % USER_COLORS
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
    segment(fraction, tint).when(name == Some(login), |bar| {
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
    fn users_get_distinct_colors_across_the_fleet() {
        let p = Appearance::ALL[0].palette();
        let host = |users: &[&str]| crate::model::Snapshot {
            ssh_user: "me".into(),
            logged_in: Some(users.iter().map(|u| u.to_string()).collect()),
            ..Default::default()
        };
        // kqian10 and rcampbe2 share a hashed slot; gchen111 hashes to the slot rcampbe2 moves to.
        let hosts = [host(&["kqian10", "rcampbe2"]), host(&["gchen111", "me"])];
        let users = UserColors::new(&hosts);
        let colors = ["kqian10", "rcampbe2", "gchen111"].map(|u| users.color(u, "me", p));
        assert!(colors[0] != colors[1] && colors[1] != colors[2] && colors[0] != colors[2]);
        assert_eq!(users.color("me", "me", p), p.mine);
    }
}
