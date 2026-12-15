use super::{Colors, row};
use crate::model::{Gpu, Memory, Snapshot};
use gpui_kit::{prelude::*, *};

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
        .h(px(height))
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

pub(super) fn color(user: &str, login: &str, p: Colors) -> u32 {
    if user == login {
        return p.mine;
    }
    let hash = user
        .bytes()
        .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b.into()));
    p.users[hash as usize % p.users.len()]
}

pub(super) fn owner_fallback(host: &Snapshot, frame: &Gpu) -> Option<&'static str> {
    // Animated utilization can lag behind the observed process list.
    let gpu = host.gpus.iter().find(|gpu| gpu.index == frame.index)?;
    if gpu
        .allocations
        .as_ref()
        .is_some_and(|owners| !owners.is_empty())
    {
        return None;
    }
    Some(if gpu.idle() {
        "Idle"
    } else if host.gpu_in_use(gpu) {
        "Unknown"
    } else {
        "—"
    })
}

pub(super) fn owner_tint(gpu: &Gpu, login: &str, p: Colors) -> u32 {
    if gpu.used_by(login) {
        return p.mine;
    }
    gpu.allocations
        .as_deref()
        .and_then(|owners| owners.first())
        .map_or(p.muted, |a| color(&a.user, login, p))
}

pub(super) fn memory_segment(fraction: f32, name: Option<&str>, login: &str, p: Colors) -> Div {
    let tint = name.map_or(p.muted, |name| color(name, login, p));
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
    use super::owner_fallback;

    #[test]
    fn extra_device_memory_does_not_add_an_owner() {
        let mut host = crate::samples::training();
        host.gpus[0].memory.used_mib = Some(101);
        assert_eq!(owner_fallback(&host, &host.gpus[0]), None);
    }

    #[test]
    fn only_active_devices_without_known_users_show_unknown() {
        let mut host = crate::samples::training();
        host.gpus[0].utilization = Some(0);
        host.gpus[0].allocations = None;
        host.processes.as_mut().unwrap()[0].user = None;
        assert_eq!(owner_fallback(&host, &host.gpus[0]), Some("Unknown"));
        host.processes = None;
        let mut frame = host.gpus[0].clone();
        frame.utilization = Some(50);
        assert_eq!(owner_fallback(&host, &frame), Some("—"));
        host.gpus[0].allocations = Some(vec![]);
        assert_eq!(owner_fallback(&host, &host.gpus[0]), Some("Idle"));
        host.gpus[0].utilization = Some(80);
        assert_eq!(owner_fallback(&host, &host.gpus[0]), Some("Unknown"));
    }
}
