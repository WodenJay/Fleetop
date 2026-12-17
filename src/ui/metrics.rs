use super::{Colors, dp, row};
use crate::model::{Memory, Snapshot};
use gpui_kit::{prelude::*, *};
use std::collections::BTreeSet;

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

/// Users keep their hashed color unless someone sorted earlier on the same host
/// already holds it; then they take the next free one. Colors repeat past 7 users.
pub(super) fn color(user: &str, host: &Snapshot, p: Colors) -> u32 {
    if user == host.ssh_user {
        return p.mine;
    }
    let home = |name: &str| {
        name.bytes()
            .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b.into())) as usize
            % p.users.len()
    };
    let mut others: BTreeSet<&str> = host
        .gpus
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
        .collect();
    others.insert(user);
    let mut taken = p.users.map(|_| false);
    for name in others {
        let start = home(name);
        let slot = (start..start + taken.len())
            .map(|i| i % taken.len())
            .find(|&i| !taken[i])
            .unwrap_or(start);
        if name == user {
            return p.users[slot];
        }
        taken[slot] = true;
    }
    unreachable!("user is in the set")
}

impl super::motion::GpuDisplay<'_> {
    pub(super) fn tint(&self, p: Colors) -> u32 {
        if self.mine {
            return p.mine;
        }
        self.owners
            .first()
            .map_or(p.muted, |a| color(&a.user, self.host, p))
    }
}

pub(super) fn memory_segment(fraction: f32, name: Option<&str>, host: &Snapshot, p: Colors) -> Div {
    let tint = name.map_or(p.muted, |name| color(name, host, p));
    segment(fraction, tint).when(name == Some(host.ssh_user.as_str()), |bar| {
        bar.child(
            div()
                .size_full()
                .bg(pattern_slash(rgba(p.panel << 8 | 0x70), 2.5, 5.)),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::color;
    use crate::settings::Appearance;

    #[test]
    fn users_on_one_host_get_distinct_colors() {
        let p = Appearance::ALL[0].palette();
        let mut host = crate::test_support::training();
        host.ssh_user = "me".into();
        host.logged_in = Some(vec!["kqian10".into(), "rcampbe2".into()]);
        assert_ne!(color("kqian10", &host, p), color("rcampbe2", &host, p));
    }
}
