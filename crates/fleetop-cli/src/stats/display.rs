use crate::{
    Options,
    output::{line, table},
};
use fleetop_core::{
    daemon::NetworkUsage,
    stats::{Metric, Query, Report, Row, Totals, View, date},
};
use std::collections::BTreeMap;

fn hours(seconds: u64) -> String {
    match seconds {
        0 => "0h".into(),
        1..=59 => format!("{seconds}s"),
        _ => format!("{:.2}h", seconds as f64 / 3600.),
    }
}

fn percent(fraction: f64) -> String {
    format!("{:.1}%", fraction * 100.)
}

fn traffic(bytes: u64) -> String {
    NetworkUsage { bytes }.to_string()
}

fn values(t: &Totals, view: View) -> [Option<String>; 7] {
    match view {
        View::Monitoring => [
            Some(traffic(t.bytes())),
            Some(traffic(t.upload)),
            Some(traffic(t.download)),
            Some(hours(t.observed_seconds)),
            Some(percent(t.coverage)),
            Some(t.interruptions.to_string()),
            None,
        ],
        View::Fleet => [
            Some(hours(t.card_seconds)),
            Some(hours(t.seconds)),
            t.occupancy().map(percent),
            t.occupancy().map(|v| percent(1. - v)),
            Some(hours(t.unknown_seconds)),
            Some(t.peak.to_string()),
            (t.efficiency.seconds > 0).then(|| format!("{:.1}%", t.efficiency.mean)),
        ],
        _ => [
            Some(hours(t.card_seconds)),
            Some(hours(t.seconds)),
            Some(t.active_days.to_string()),
            Some(t.peak.to_string()),
            Some(hours(t.exclusive_seconds)),
            Some(hours(t.shared_seconds)),
            None,
        ],
    }
}

fn totals<'a>(
    options: &Options,
    view: View,
    title: &str,
    rows: impl Iterator<Item = (String, &'a Totals)>,
) {
    let header = match view {
        View::Monitoring => [
            title, "Total", "Upload", "Download", "Observed", "Coverage", "Breaks", "",
        ],
        View::Fleet => [
            title,
            "Card time",
            "Time",
            "Occupancy",
            "Idle",
            "Unknown",
            "Peak",
            "Efficiency",
        ],
        _ => [
            title,
            "Card time",
            "Time",
            "Days",
            "Peak",
            "Exclusive",
            "Shared",
            "",
        ],
    };
    let rows: Vec<_> = rows.map(|(name, t)| (name, values(t, view))).collect();
    if rows.is_empty() {
        return;
    }
    line("");
    table(
        options,
        header,
        rows.iter().map(|(name, cells)| {
            let [a, b, c, d, e, f, g] = cells.each_ref().map(Option::as_deref);
            [Some(name.as_str()), a, b, c, d, e, f, g]
        }),
    );
}

fn metrics(options: &Options, t: &Totals) {
    let rows = [
        ("CPU %", &t.cpu),
        ("Efficiency %", &t.efficiency),
        ("Utilization %", &t.utilization),
        ("Memory MiB", &t.memory_mib),
        ("Temperature °C", &t.temperature_c),
        ("Power W", &t.power_w),
    ]
    .map(|(name, m)| {
        [
            Some(name.to_owned()),
            mean(m),
            peak(m),
            Some(hours(m.seconds)),
        ]
    });
    line("");
    table(
        options,
        ["Metric", "Mean", "Peak", "Observed"],
        rows.iter().map(|r| r.each_ref().map(Option::as_deref)),
    );
    if t.power_w.seconds > 0 {
        line(format!("Estimated energy: {:.3} kWh", t.energy_kwh));
    }
}

fn mean(m: &Metric) -> Option<String> {
    (m.seconds > 0).then(|| format!("{:.1}", m.mean))
}

fn peak(m: &Metric) -> Option<String> {
    (m.seconds > 0).then(|| format!("{:.1}", m.peak))
}

fn availability(report: &Report, free_cards: u32) {
    line(format!(
        "\nAvailability: at least {free_cards} free per server (% of observed time)"
    ));
    let days = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    for start in [0, 12] {
        let header = (start..start + 12)
            .map(|h| format!("{h:>5}"))
            .collect::<String>();
        line(format!("Day{header}"));
        for (day, name) in days.iter().enumerate() {
            let mut row = name.to_string();
            for h in start..start + 12 {
                let cell = report
                    .availability
                    .get(day * 24 + h)
                    .copied()
                    .flatten()
                    .map_or_else(|| "—".into(), |v| format!("{:.0}", 100. * v));
                row.push_str(&format!("{cell:>5}"));
            }
            line(row);
        }
    }
}

fn name(row: &Row) -> String {
    let mut label = row.name.clone();
    if row.me {
        label.push_str(" (You)");
    }
    if row.removed {
        label.push_str(" (removed)");
    }
    label
}

pub(super) fn show(
    options: &Options,
    query: &Query,
    report: &Report,
    flags: &BTreeMap<String, String>,
) {
    let view = report.view;
    let title = match view {
        View::Me => query.user.as_deref().unwrap_or("Me"),
        View::Fleet => "Fleet",
        View::Leaderboard => "Leaderboard",
        View::Monitoring => "Monitoring",
    };
    let range = report.range;
    line(format!(
        "{}  {} – {}",
        title.replace(char::is_control, " "),
        date(range.start),
        date((range.end - 1).max(range.start))
    ));
    line(format!(
        "Coverage: {}{}",
        percent(report.totals.coverage),
        if report.totals.history_truncated {
            "  History truncated — remote buffer filled. Gaps are excluded."
        } else if report.totals.coverage < 1. {
            "  Incomplete — gaps are excluded."
        } else {
            ""
        }
    ));
    if view == View::Monitoring {
        line(format!(
            "Lifetime traffic: {}",
            traffic(report.lifetime_bytes)
        ));
        if report.legacy_bytes > 0 {
            line(format!(
                "Includes {} without dates or directions.",
                traffic(report.legacy_bytes)
            ));
        }
        line(format!(
            "Storage: {}  {}  Since: {}",
            report.path.display(),
            traffic(report.size),
            report.since.as_deref().unwrap_or("—")
        ));
    }
    totals(
        options,
        view,
        "Period",
        [
            ("Selected", Some(&report.totals)),
            ("Previous", report.previous.as_ref()),
            ("Year ago", report.year_ago.as_ref()),
        ]
        .into_iter()
        .filter_map(|(s, t)| Some((s.into(), t?))),
    );
    if view == View::Fleet {
        metrics(options, &report.totals);
        availability(report, query.free_cards);
        if flags.contains_key("--hourly") {
            let rows: Vec<_> = report
                .hourly
                .iter()
                .map(|h| {
                    let time = Some(h.label());
                    [
                        Some(h.server.clone()),
                        time,
                        mean(&h.cpu),
                        peak(&h.cpu),
                        Some(hours(h.cpu.seconds)),
                    ]
                })
                .collect();
            line("");
            table(
                options,
                ["Server", "Local hour", "CPU mean %", "Peak %", "Observed"],
                rows.iter().map(|r| r.each_ref().map(Option::as_deref)),
            );
        }
    }
    totals(
        options,
        view,
        "Date",
        report.days.iter().map(|(day, t)| (day.clone(), t)),
    );
    if view == View::Leaderboard {
        totals(
            options,
            view,
            "User",
            report.users.iter().map(|row| {
                let mut label = name(row);
                if let Some(rank) = row.rank {
                    label = format!("#{rank} {label}");
                }
                if let Some(previous) = row.previous_rank {
                    label.push_str(&format!(" (prev #{previous})"));
                }
                (label, &row.totals)
            }),
        );
    } else {
        totals(
            options,
            view,
            "Server",
            report.servers.iter().map(|r| (name(r), &r.totals)),
        );
        totals(
            options,
            view,
            "Model",
            report.models.iter().map(|r| (name(r), &r.totals)),
        );
        if flags.contains_key("--devices") {
            totals(
                options,
                view,
                "Server / Device",
                report.servers.iter().flat_map(|r| {
                    r.devices
                        .iter()
                        .map(move |d| (format!("{} / {} {}", name(r), d.name, d.model), &d.totals))
                }),
            );
        }
    }
    if flags.contains_key("--daily") {
        let groups = if view == View::Leaderboard {
            vec![("User", &report.users)]
        } else {
            vec![("Server", &report.servers), ("Model", &report.models)]
        };
        for (title, rows) in groups {
            totals(
                options,
                view,
                &format!("{title} / Date"),
                rows.iter().flat_map(|r| {
                    r.days
                        .iter()
                        .map(move |(d, t)| (format!("{} / {d}", name(r)), t))
                }),
            );
        }
    }
}
