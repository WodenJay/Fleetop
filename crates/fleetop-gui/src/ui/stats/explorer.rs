use super::*;
use overview::{heading, hours, panel};

use stats::Column;
#[derive(Default)]
pub(super) struct Sort {
    column: Column,
    reverse: bool,
    sensors: bool,
}

pub(super) fn render(app: &Fleetop, r: &Report, cx: &Context<Fleetop>) -> Div {
    let s = &app.stats;
    let p = palette(cx);
    let board = r.view == View::Leaderboard;
    let traffic = r.view == View::Monitoring;
    let by_model = s.by_model && !traffic;
    let source = if board {
        &r.users
    } else if by_model {
        &r.models
    } else {
        &r.servers
    };
    let mut rows: Vec<_> = source.iter().enumerate().collect();
    rows.sort_by(|(_, a), (_, b)| {
        let order = if s.sort.column.default_ascending() {
            s.sort.column.compare(r.view, a, b)
        } else {
            s.sort.column.compare(r.view, b, a)
        };
        if s.sort.reverse {
            order.reverse()
        } else {
            order
        }
    });
    let controls = row()
        .justify_between()
        .child(heading(if board {
            format!("{} users", rows.len())
        } else if by_model {
            format!("{} models", rows.len())
        } else {
            format!("{} hosts", rows.len())
        }))
        .when(r.view == View::Fleet, |d| {
            d.child(
                Button::new("stats-fleet-view")
                    .small()
                    .ghost()
                    .label(if s.sort.sensors {
                        "Show activity"
                    } else {
                        "Show efficiency"
                    })
                    .on_click(cx.listener(|app, _, _, cx| {
                        let sort = &mut app.stats.sort;
                        sort.sensors = !sort.sensors;
                        sort.column = Column::Usage;
                        sort.reverse = false;
                        cx.notify();
                    })),
            )
        })
        .when(!board && !traffic, |d| {
            d.child(
                row()
                    .gap(dp(3.))
                    .children([(false, "Host"), (true, "Model")].into_iter().map(
                        |(model, label)| {
                            Button::new(label)
                                .small()
                                .ghost()
                                .label(label)
                                .when(model == by_model, |b| b.bg(rgb(p.mine).opacity(0.16)))
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.stats.by_model = model;
                                    app.stats.expanded = None;
                                    cx.notify();
                                }))
                        },
                    )),
            )
        });
    let mut columns = vec![(
        Column::Name,
        if board {
            "User"
        } else if by_model {
            "Model"
        } else {
            "Host"
        },
    )];
    if traffic {
        columns.extend([
            (Column::Usage, "Traffic"),
            (Column::Upload, "Upload"),
            (Column::Download, "Download"),
            (Column::Time, "Observed"),
            (Column::Coverage, "Coverage"),
            (Column::Breaks, "Breaks"),
        ]);
    } else if r.view == View::Fleet && s.sort.sensors {
        columns.extend([
            (Column::Usage, "card·h"),
            (Column::Occupancy, "Occupied"),
            (Column::Idle, "Free"),
            (Column::Unknown, "Unknown"),
            (Column::Efficiency, "Efficiency"),
        ]);
    } else {
        columns.extend([
            (Column::Usage, "card·h"),
            (Column::Time, "Time"),
            (Column::Days, "Days"),
            (Column::Peak, "Peak"),
            (Column::Shared, "Shared"),
            (Column::Exclusive, "Exclusive"),
        ]);
    }
    let head = row()
        .h(dp(36.))
        .text_size(dp(12.))
        .text_color(rgb(p.secondary))
        .when(board, |d| d.child(div().w(dp(76.)).child("Rank")))
        .children(columns.iter().map(|&(column, label)| {
            row()
                .id(("stats-sort", column as usize))
                .flex_1()
                .min_w_0()
                .when(column == Column::Name, |d| d.min_w(dp(92.)))
                .when(column != Column::Name, |d| d.justify_end())
                .cursor_pointer()
                .hover(move |d| d.text_color(rgb(p.text)))
                .child(label)
                .when(s.sort.column == column, |d| {
                    d.child(
                        Icon::new(if s.sort.reverse == column.default_ascending() {
                            IconName::ArrowDown
                        } else {
                            IconName::ArrowUp
                        })
                        .size(dp(12.)),
                    )
                })
                .on_click(cx.listener(move |app, _, _, cx| {
                    let sort = &mut app.stats.sort;
                    sort.reverse = sort.column == column && !sort.reverse;
                    sort.column = column;
                    cx.notify()
                }))
        }));
    let mut table = panel(p).py(dp(6.)).child(head).when(rows.is_empty(), |d| {
        d.child(
            div()
                .py(dp(32.))
                .text_center()
                .text_color(rgb(p.secondary))
                .child("No observations match this period and filters."),
        )
    });
    let first = calendar::parse_day(&stats::date(r.range.start));
    let last = calendar::parse_day(&stats::date((r.range.end - 1).max(r.range.start)));
    for (rank, item) in rows {
        let name = item.name.clone();
        let t = &item.totals;
        let open = s.expanded.as_ref() == Some(&name);
        let label = format!(
            "{}{}",
            name,
            if item.removed {
                " · Removed"
            } else if item.me {
                " · You"
            } else {
                ""
            }
        );
        let value = |c| match c {
            Column::Time => format!(
                "{} h",
                hours(if traffic {
                    t.observed_seconds
                } else {
                    t.seconds
                })
            ),
            Column::Days => t.active_days.to_string(),
            Column::Peak => t.peak.to_string(),
            Column::Usage if traffic => NetworkUsage { bytes: t.bytes() }.to_string(),
            Column::Usage => hours(t.card_seconds),
            Column::Shared => format!("{} h", hours(t.shared_seconds)),
            Column::Upload => NetworkUsage { bytes: t.upload }.to_string(),
            Column::Download => NetworkUsage { bytes: t.download }.to_string(),
            Column::Coverage => format!("{:.1}%", 100. * t.coverage),
            Column::Name => label.clone(),
            Column::Exclusive => format!("{} h", hours(t.exclusive_seconds)),
            Column::Breaks => t.interruptions.to_string(),
            Column::Occupancy => t
                .occupancy()
                .map_or_else(|| "—".into(), |v| format!("{:.1}%", v * 100.)),
            Column::Idle => t
                .occupancy()
                .map_or_else(|| "—".into(), |v| format!("{:.1}%", (1. - v) * 100.)),
            Column::Unknown => format!("{} h", hours(t.unknown_seconds)),
            Column::Efficiency => {
                if t.efficiency.seconds == 0 {
                    "—".into()
                } else {
                    format!("{:.1}%", t.efficiency.mean)
                }
            }
        };
        let line = row()
            .id(("stats-resource", rank))
            .h(dp(43.))
            .border_t_1()
            .border_color(rgb(p.line))
            .cursor_pointer()
            .hover(move |d| d.bg(rgb(p.hover)))
            .when(item.me, |d| d.bg(rgb(p.mine).opacity(0.16)))
            .when(board, |d| {
                let position = item.rank.unwrap_or(rank + 1);
                let change = item.previous_rank.map(|prev| prev as i64 - position as i64);
                d.child(
                    row()
                        .w(dp(76.))
                        .gap(dp(6.))
                        .child(position.to_string())
                        .when_some(change.filter(|n| *n != 0), |d, n| {
                            d.child(
                                div()
                                    .text_color(rgb(if n > 0 { p.online } else { p.secondary }))
                                    .child(format!("{n:+}")),
                            )
                        }),
                )
            })
            .children(columns.iter().map(|&(c, _)| {
                row()
                    .flex_1()
                    .min_w_0()
                    .when(c == Column::Name, |d| {
                        d.min_w(dp(92.)).gap(dp(6.)).child(
                            Icon::new(if open {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            })
                            .size(dp(13.)),
                        )
                    })
                    .when(c != Column::Name, |d| d.justify_end())
                    .when(c == Column::Usage, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .child(div().truncate().child(value(c)))
            }))
            .on_click(cx.listener(move |app, _, _, cx| {
                let s = &mut app.stats;
                if board {
                    s.leaderboard = Some(s.query.clone());
                    s.query.view = View::Me;
                    s.query.user = Some(name.clone());
                    s.tab = Tab::Overview;
                    s.day = None;
                    app.load_stats(cx);
                } else if by_model {
                    s.query.model = Some(name.clone());
                    s.by_model = false;
                    s.expanded = None;
                    app.load_stats(cx);
                } else {
                    s.expanded = (!open).then(|| name.clone());
                    cx.notify();
                }
            }));
        table = table.child(line);
        if !board && let (Some(first), Some(last)) = (first, last) {
            table = table.child(matrix(item, first, last, traffic, p, cx));
        }
        if open && !board {
            let mut detail = div()
                .flex()
                .flex_col()
                .p(dp(10.))
                .gap(dp(6.))
                .text_size(dp(12.))
                .bg(rgb(p.raised));
            if traffic {
                detail = detail.child(format!("{} connection interruptions", t.interruptions));
            }
            for d in &item.devices {
                let t = &d.totals;
                detail = detail.child(
                    row()
                        .gap(dp(12.))
                        .child(div().flex_1().truncate().child(d.name.clone()))
                        .child(d.model.clone())
                        .child(format!("{} card·h", hours(t.card_seconds)))
                        .when(r.view == View::Fleet, |d| {
                            d.child(format!(
                                "{} h free · {} h unknown",
                                hours(t.idle_seconds),
                                hours(t.unknown_seconds)
                            ))
                        }),
                );
            }
            if r.view == View::Fleet {
                let hours: Vec<_> = r.hourly.iter().filter(|h| h.server == item.name).collect();
                if !hours.is_empty() {
                    let lines = hours.into_iter().map(|h| {
                        div().child(format!(
                            "{}     {:.1}% mean     {:.1}% peak     {} s observed",
                            h.label(),
                            h.cpu.mean,
                            h.cpu.peak,
                            h.cpu.seconds
                        ))
                    });
                    detail = detail.child(heading("Hourly CPU")).child(
                        div()
                            .id(("cpu-hours", rank))
                            .max_h(dp(180.))
                            .overflow_y_scroll()
                            .children(lines),
                    );
                }
            }
            table = table.child(detail);
        }
    }
    div()
        .flex()
        .flex_col()
        .gap(dp(12.))
        .child(controls)
        .child(table)
}

fn matrix(
    item: &Row,
    first: time::Date,
    last: time::Date,
    traffic: bool,
    p: Colors,
    cx: &Context<Fleetop>,
) -> Div {
    let value = |t: &Totals| if traffic { t.bytes() } else { t.card_seconds };
    let days = (last - first).whole_days() + 1;
    let stride = (days + 60) / 61;
    let peak = item.days.values().map(value).max().unwrap_or(0).max(1);
    row()
        .gap(dp(2.))
        .pb(dp(8.))
        .children((0..days).step_by(stride.max(1) as usize).map(|i| {
            let start = first + time::Duration::days(i);
            let end = last.min(start.saturating_add(time::Duration::days(stride - 1)));
            let from = start.to_string();
            let to = end.to_string();
            let n = item
                .days
                .range(from.clone()..=to)
                .map(|(_, t)| value(t))
                .max();
            let label = if stride == 1 {
                from.clone()
            } else {
                format!("{from} – {end}")
            };
            let color = n.map_or(p.line, |v| if v == 0 { p.raised } else { p.mine });
            div()
                .id((SharedString::from(item.name.clone()), i as usize))
                .h(dp(7.))
                .flex_1()
                .rounded(dp(2.))
                .bg(rgb(color))
                .opacity(n.map_or(0.4, |v| 0.25 + 0.75 * v as f32 / peak as f32))
                .tooltip(move |w, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(label.clone()).build(w, cx)
                })
                .when(!traffic, |d| {
                    d.cursor_pointer()
                        .on_click(cx.listener(move |app, _, _, cx| app.stats_day(from.clone(), cx)))
                })
        }))
}
