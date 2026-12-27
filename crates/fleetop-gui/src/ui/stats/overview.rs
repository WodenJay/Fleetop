use super::*;
use gpui_kit::component::tooltip::Tooltip;
use std::cmp::Reverse;

pub(super) fn panel(p: Colors) -> Div {
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .rounded(dp(12.))
        .p(dp(16.))
        .bg(rgb(p.panel))
        .border_1()
        .border_color(rgb(p.line))
}

pub(super) fn heading(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(dp(14.5))
        .line_height(dp(21.))
        .font_weight(FontWeight::SEMIBOLD)
        .truncate()
        .child(text.into())
}

fn number(n: f64) -> String {
    if n > 0. && n < 0.1 {
        "<0.1".into()
    } else if n >= 100. || n.fract() == 0. {
        format!("{n:.0}")
    } else {
        format!("{n:.1}")
    }
}

pub(super) fn hours(seconds: u64) -> String {
    number(seconds as f64 / 3600.)
}

fn bytes(n: f64) -> (f64, &'static str) {
    let mut v = n / 1000.;
    for unit in ["KB", "MB"] {
        if (v * 10.).round() < 10000. {
            return (v, unit);
        }
        v /= 1000.;
    }
    (v, "GB")
}

#[derive(Clone, Copy)]
enum Unit {
    Hours,
    CardHours,
    Count,
    Fraction,
    Percent,
    Energy,
    Bytes,
}

fn change(n: f64, old: f64, unit: Unit) -> String {
    let delta = n - old;
    if delta == 0. {
        return "No change".into();
    }
    match unit {
        Unit::Count => format!("{delta:+.0}"),
        Unit::Fraction => format!("{:+.1} pp", 100. * delta),
        Unit::Percent => format!("{delta:+.1} pp"),
        _ if old == 0. => "New".into(),
        _ => format!("{:+.1}%", delta * 100. / old),
    }
}

type Measure = (&'static str, Unit, fn(&Totals) -> Option<f64>);

fn measures(view: View) -> [Measure; 4] {
    match view {
        View::Fleet => [
            ("Occupied", Unit::Fraction, Totals::occupancy),
            ("Free", Unit::Fraction, |t| t.occupancy().map(|n| 1. - n)),
            ("Avg. utilization", Unit::Percent, |t| {
                (t.utilization.seconds > 0).then_some(t.utilization.mean)
            }),
            ("Est. energy", Unit::Energy, |t| {
                (t.power_w.seconds > 0).then_some(t.energy_kwh)
            }),
        ],
        View::Monitoring => [
            ("Network usage", Unit::Bytes, |t| Some(t.bytes() as f64)),
            ("Downloaded", Unit::Bytes, |t| Some(t.download as f64)),
            ("Uploaded", Unit::Bytes, |t| Some(t.upload as f64)),
            ("Coverage", Unit::Fraction, |t| Some(t.coverage)),
        ],
        _ => [
            ("GPU-hours", Unit::CardHours, |t| {
                Some(t.card_seconds as f64)
            }),
            ("Usage time", Unit::Hours, |t| Some(t.seconds as f64)),
            ("Active days", Unit::Count, |t| Some(t.active_days as f64)),
            ("Peak GPUs", Unit::Count, |t| Some(t.peak as f64)),
        ],
    }
}

fn observed(t: &Totals) -> bool {
    t.observed_seconds > 0 || t.card_seconds > 0 || t.idle_seconds > 0 || t.bytes() > 0
}

fn summary(report: &Report, p: Colors, days: usize) -> Div {
    div()
        .grid()
        .grid_cols(4)
        .children(
            measures(report.view)
                .into_iter()
                .enumerate()
                .map(|(i, (label, unit, get))| {
                    let n = get(&report.totals).filter(|_| {
                        report.view == View::Fleet
                            || matches!(unit, Unit::Fraction | Unit::Bytes)
                            || observed(&report.totals)
                    });
                    let (value, suffix) = match (n, unit) {
                        (None, _) => ("—".into(), String::new()),
                        (Some(n), Unit::Fraction) => (number(n * 100.), "%".into()),
                        (Some(n), Unit::Percent) => (number(n), "%".into()),
                        (Some(n), Unit::CardHours) => (hours(n as u64), "GPU·h".into()),
                        (Some(n), Unit::Hours) => (hours(n as u64), "h".into()),
                        (Some(n), Unit::Bytes) => {
                            let (v, u) = bytes(n);
                            (number(v), u.into())
                        }
                        (Some(n), Unit::Count) => (
                            number(n),
                            if i == 2 {
                                format!("/ {days}")
                            } else {
                                String::new()
                            },
                        ),
                        (Some(n), Unit::Energy) => (number(n), "kWh".into()),
                    };
                    let cmp = [
                        ("vs previous", &report.previous),
                        ("vs last year", &report.year_ago),
                    ];
                    div()
                        .min_w_0()
                        .when(i > 0, |d| {
                            d.pl(dp(20.)).border_l_1().border_color(rgb(p.line))
                        })
                        .text_size(dp(12.5))
                        .line_height(dp(18.))
                        .text_color(rgb(p.secondary))
                        .child(div().truncate().child(label))
                        .child(
                            row()
                                .h(dp(35.))
                                .gap(dp(5.))
                                .child(
                                    div()
                                        .text_color(rgb(p.text))
                                        .text_size(dp(25.))
                                        .line_height(dp(32.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .truncate()
                                        .child(value),
                                )
                                .child(div().mt(dp(6.)).truncate().child(suffix)),
                        )
                        .children(cmp.into_iter().filter_map(|(title, period)| {
                            let old = period.as_ref()?;
                            let previous = get(old).filter(|_| observed(old));
                            let s = n
                                .zip(previous)
                                .map_or_else(|| "—".into(), |(a, b)| change(a, b, unit));
                            let color = if n > previous && previous.is_some() {
                                p.online
                            } else if n.is_some() && n < previous {
                                p.note
                            } else {
                                p.secondary
                            };
                            Some(
                                row()
                                    .text_size(dp(11.))
                                    .line_height(dp(15.))
                                    .gap(dp(5.))
                                    .child(div().text_color(rgb(color)).child(s))
                                    .child(div().truncate().child(title)),
                            )
                        }))
                }),
        )
}

fn swatch(color: u32) -> Div {
    div()
        .size(dp(9.))
        .flex_shrink_0()
        .rounded(dp(2.))
        .bg(rgb(color))
}

fn color(p: Colors, i: usize) -> u32 {
    if i == 0 {
        p.mine
    } else {
        p.users[(i - 1) % p.users.len()]
    }
}

pub(super) fn scale_key(accent: u32, p: Colors) -> Div {
    row()
        .gap(dp(4.))
        .text_size(dp(11.))
        .text_color(rgb(p.secondary))
        .child("Less")
        .children((0..5).map(|i| swatch(accent).size(dp(12.)).opacity(0.1 + 0.225 * i as f32)))
        .child("More")
}

fn availability(report: &Report, cards: u32, p: Colors) -> Div {
    let accent = p.users[0];
    panel(p)
        .gap(dp(11.))
        .child(
            row()
                .justify_between()
                .child(heading("When are GPUs free?"))
                .child(scale_key(accent, p)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(dp(4.))
                .text_size(dp(11.))
                .text_color(rgb(p.secondary))
                .child(
                    div()
                        .ml(dp(36.))
                        .grid()
                        .grid_cols(24)
                        .children((0..24).map(|h| {
                            div()
                                .text_center()
                                .when(h % 3 == 0, |d| d.child(format!("{h:02}")))
                        })),
                )
                .children(calendar::WEEK.iter().enumerate().map(|(day, &name)| {
                    row().child(div().w(dp(36.)).child(name)).child(
                        div()
                            .flex_1()
                            .grid()
                            .grid_cols(24)
                            .gap(dp(4.))
                            .children((0..24).map(|h| {
                                let i = day * 24 + h;
                                let v = report.availability.get(i).copied().flatten();
                                let value = v.map_or_else(
                                    || "No observations".into(),
                                    |n| format!("{:.1}% available", n * 100.),
                                );
                                let tip = format!("{name} {h:02}:00 · {value}");
                                div()
                                    .id(("available", i))
                                    .h(dp(17.))
                                    .rounded(dp(3.))
                                    .bg(v.map_or(rgb(p.raised), |n| {
                                        rgb(accent).opacity(0.1 + 0.9 * n as f32)
                                    }))
                                    .hover(move |s| s.border_1().border_color(rgb(p.text)))
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(tip.clone()).build(window, cx)
                                    })
                            })),
                    )
                })),
        )
        .child(
            div()
                .text_size(dp(11.5))
                .text_color(rgb(p.secondary))
                .child(format!(
                    "Share of observed host time with at least {} free {} · Local time",
                    cards.max(1),
                    if cards <= 1 { "GPU" } else { "GPUs" }
                )),
        )
}

pub(super) fn breakdown(
    report: &Report,
    day: Option<&str>,
    by_model: bool,
    cx: &Context<Fleetop>,
) -> Div {
    let p = palette(cx);
    let compact = day.is_some();
    let traffic = report.view == View::Monitoring;
    let value = |t: &Totals| if traffic { t.bytes() } else { t.card_seconds };
    let total = day.map_or_else(
        || value(&report.totals),
        |s| report.days.get(s).map_or(0, value),
    );
    let rows = if by_model {
        &report.models
    } else {
        &report.servers
    };
    let mut top: Vec<_> = rows
        .iter()
        .enumerate()
        .filter_map(|(index, r)| {
            let t = if let Some(day) = day {
                r.days.get(day)?
            } else {
                &r.totals
            };
            let n = value(t);
            (n > 0).then_some((index, r, n))
        })
        .collect();
    top.sort_by_key(|&(_, _, n)| Reverse(n));
    let title = match (by_model, compact, report.view) {
        (true, false, View::Fleet) => "Occupied GPU-hours",
        (true, _, _) => "By GPU model",
        (_, true, _) => "By host",
        (_, _, View::Fleet) => "Busiest hosts",
        (_, _, View::Monitoring) => "Traffic by host",
        _ => "Top hosts",
    };
    let id = if by_model {
        "stats-model"
    } else {
        "stats-host"
    };
    let head = row()
        .justify_between()
        .child(heading(title).when(compact, |d| d.text_size(dp(12.5))))
        .when(!compact, |d| {
            d.child(
                row()
                    .id(id)
                    .gap(dp(5.))
                    .text_size(dp(12.))
                    .text_color(rgb(p.mine))
                    .cursor_pointer()
                    .hover(move |s| s.text_color(rgb(p.text)))
                    .child("View all")
                    .child(Icon::new(IconName::ChevronRight).size(dp(13.)))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.stats_explore(None, None, None, by_model, cx)
                    })),
            )
        });
    let list = if compact {
        div().flex().flex_col()
    } else {
        panel(p)
    };
    list.child(head)
        .gap(dp(if compact { 2. } else { 5. }))
        .when(top.is_empty(), |d| {
            d.child(
                div()
                    .text_color(rgb(p.secondary))
                    .text_size(dp(12.))
                    .child(if traffic {
                        "No traffic recorded"
                    } else {
                        "No usage recorded"
                    }),
            )
        })
        .children(top.into_iter().take(4).map(|(index, r, n)| {
            let fraction = n as f32 / total.max(1) as f32;
            let slot = if by_model {
                index
            } else {
                report
                    .models
                    .iter()
                    .position(|m| m.name == r.model)
                    .unwrap_or(index)
            };
            let tint = color(p, slot);
            let name = r.name.clone();
            let day = day.map(str::to_owned);
            let label = if r.removed {
                format!("{name} (removed)")
            } else {
                name.clone()
            };
            let amount = if traffic {
                let (v, u) = bytes(n as f64);
                format!("{} {u}", number(v))
            } else {
                format!("{} h", hours(n))
            };
            let tip = format!("{label} · {amount}");
            row()
                .id((id, index))
                .h(dp(if compact { 20. } else { 26. }))
                .gap(dp(7.))
                .text_size(dp(if compact { 11.5 } else { 12.5 }))
                .rounded(dp(4.))
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(p.raised)))
                .child(swatch(tint))
                .child(div().w(relative(0.31)).truncate().child(label))
                .child(
                    metrics::track(6., p)
                        .flex_1()
                        .min_w_0()
                        .child(metrics::segment(fraction, tint).rounded_full()),
                )
                .child(
                    div()
                        .w(dp(if traffic {
                            76.
                        } else if compact {
                            54.
                        } else {
                            62.
                        }))
                        .text_right()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(amount),
                )
                .child(
                    div()
                        .w(dp(35.))
                        .text_size(dp(11.5))
                        .text_color(rgb(p.secondary))
                        .text_right()
                        .child(format!("{:.0}%", fraction * 100.)),
                )
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.stats_explore(
                        day.clone(),
                        by_model.then(|| name.clone()),
                        (!by_model).then(|| name.clone()),
                        false,
                        cx,
                    )
                }))
        }))
}

#[derive(Default)]
struct Bar {
    parts: [u64; 5],
    observed: bool,
}

fn bars(report: &Report, first: time::Date, days: usize, step: usize) -> Vec<Bar> {
    let mut bars: Vec<_> = (0..days.div_ceil(step)).map(|_| Bar::default()).collect();
    for (day, t) in &report.days {
        let Some(date) = calendar::parse_day(day) else {
            continue;
        };
        let Some(bar) = bars.get_mut((date - first).whole_days() as usize / step) else {
            continue;
        };
        bar.observed |= observed(t);
        if report.view == View::Monitoring {
            bar.parts[0] += t.download;
            bar.parts[1] += t.upload;
        } else {
            let mut other = t.card_seconds;
            for (index, r) in report.models.iter().take(4).enumerate() {
                let seconds = r.days.get(day).map_or(0, |d| d.card_seconds).min(other);
                bar.parts[index] += seconds;
                other -= seconds;
            }
            bar.parts[4] += other;
        }
    }
    bars
}

fn trend(report: &Report, first: time::Date, days: usize, cx: &Context<Fleetop>) -> Div {
    let p = palette(cx);
    let traffic = report.view == View::Monitoring;
    let step = days.div_ceil(62);
    let bars = bars(report, first, days, step);
    let count = bars.len();
    let peak = bars
        .iter()
        .map(|b| b.parts.iter().sum::<u64>())
        .max()
        .unwrap_or(0);
    let (unit, scale) = if traffic {
        let (n, unit) = bytes(peak.max(1) as f64);
        (unit, peak.max(1) as f64 / n)
    } else {
        ("GPU·h", 3600.)
    };
    let max = peak.max(1) as f64 / scale;
    let order = 10_f64.powf((max / 4.).log10().floor());
    let tick = [1., 2., 2.5, 5., 10.]
        .into_iter()
        .map(|n| n * order)
        .find(|v| 4. * v >= max)
        .unwrap_or(max / 4.);
    let title = if traffic {
        format!("traffic · {unit}")
    } else {
        "GPU-hours".into()
    };
    let title = if step == 1 {
        format!("Daily {title}")
    } else {
        format!("{step}-day totals · {title}")
    };
    let mut names: Vec<_> = if traffic {
        vec!["Download", "Upload"]
    } else {
        report
            .models
            .iter()
            .take(4)
            .map(|r| r.name.as_str())
            .collect()
    };
    if bars.iter().any(|bar| bar.parts[4] > 0) {
        names.push("Other");
    }
    let legend = row()
        .min_w_0()
        .gap(dp(12.))
        .text_size(dp(11.5))
        .text_color(rgb(p.secondary))
        .children(names.iter().enumerate().map(|(i, &name)| {
            row()
                .min_w_0()
                .gap(dp(5.))
                .child(swatch(color(p, i)))
                .child(div().truncate().child(name.to_owned()))
        }));
    let header = row()
        .gap(dp(12.))
        .justify_between()
        .child(heading(title).flex_shrink_0())
        .child(legend);
    if !bars.iter().any(|b| b.observed) {
        return panel(p).child(header).child(
            row()
                .h(dp(208.))
                .justify_center()
                .text_color(rgb(p.secondary))
                .child("No observations for this period"),
        );
    }
    let graph = div()
        .relative()
        .flex_1()
        .h(dp(168.))
        .children((0..5).map(|i| {
            div()
                .absolute()
                .bottom(dp(i as f32 * 42.))
                .w_full()
                .border_b_1()
                .border_color(rgb(p.line))
                .child(
                    div()
                        .absolute()
                        .right(relative(1.))
                        .w(dp(51.))
                        .text_right()
                        .whitespace_nowrap()
                        .top(dp(-8.))
                        .mr(dp(7.))
                        .child(if peak == 0 && i != 0 {
                            String::new()
                        } else {
                            format_tick(tick * i as f64)
                        }),
                )
        }));
    let graph = graph.child(row().size_full().children(bars.into_iter().enumerate().map(
        |(i, b)| {
            let date = first + time::Duration::days((i * step) as i64);
            let last = first + time::Duration::days((((i + 1) * step).min(days) - 1) as i64);
            let iso = date.to_string();
            let mut tip = if step == 1 {
                iso.clone()
            } else {
                format!("{iso} – {last}")
            };
            if !b.observed {
                tip.push_str(" · No observations");
            } else {
                for (name, n) in names.iter().zip(b.parts) {
                    if n > 0 || traffic {
                        tip.push_str(&format!(" · {name} {} {unit}", number(n as f64 / scale)));
                    }
                }
                if b.parts.iter().all(|n| *n == 0) && !traffic {
                    tip.push_str(" · 0 GPU·h");
                }
            }
            let stride = count.div_ceil(9);
            let show = i == 0 || i + 1 == count || (i.is_multiple_of(stride) && count - i > stride);
            let label = if days > 365 {
                format!("{}/{:02}", date.month() as u8, date.year() % 100)
            } else if days > 31 || i == 0 || date.day() == 1 {
                format!("{}/{}", date.month() as u8, date.day())
            } else {
                date.day().to_string()
            };
            div()
                .id(("trend-bar", i))
                .relative()
                .h_full()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col_reverse()
                .items_center()
                .hover(move |s| s.bg(rgb(p.hover).opacity(0.2)))
                .children(b.parts.into_iter().enumerate().filter(|&(_, n)| n > 0).map(
                    |(index, n)| {
                        let height = 168. * (n as f64 / scale) / (4. * tick);
                        div()
                            .rounded(dp(2.))
                            .w(relative(0.7))
                            .max_w(dp(58.))
                            .bg(rgb(color(p, index)))
                            .h(dp(height as f32))
                            .min_h(dp(1.))
                    },
                ))
                .when(!b.observed, |d| {
                    d.child(
                        div()
                            .h(dp(2.))
                            .w(relative(0.4))
                            .max_w(dp(12.))
                            .bg(rgb(p.muted)),
                    )
                })
                .when(show, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(dp(174.))
                            .whitespace_nowrap()
                            .when(i == 0, |d| d.left_0())
                            .when(i != 0 && i + 1 == count, |d| d.right_0())
                            .child(label),
                    )
                })
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .when(step == 1, |d| {
                    d.cursor_pointer()
                        .on_click(cx.listener(move |app, _, _, cx| {
                            if traffic {
                                app.stats_explore(Some(iso.clone()), None, None, false, cx)
                            } else {
                                app.stats_day(iso.clone(), cx)
                            }
                        }))
                })
        },
    )));
    panel(p).gap(dp(18.)).child(header).child(
        row()
            .ml(dp(50.))
            .mr(dp(4.))
            .mb(dp(22.))
            .text_size(dp(11.))
            .line_height(dp(16.))
            .text_color(rgb(p.secondary))
            .child(graph.with_animation(
                ("trend", first.to_julian_day() as usize),
                Animation::new(std::time::Duration::from_millis(160)),
                |g, t| g.opacity(1. - 0.35 * (1. - t).powi(3)),
            )),
    )
}

fn format_tick(value: f64) -> String {
    if value == 0. {
        return "0".into();
    }
    let digits = (2. - value.log10().floor()).clamp(0., 5.) as usize;
    let text = format!("{value:.digits$}");
    if digits == 0 {
        text
    } else {
        text.trim_end_matches('0').trim_end_matches('.').into()
    }
}

fn fleet_readings(t: &Totals, p: Colors) -> Div {
    panel(p)
        .gap(dp(9.))
        .child(heading("Fleet readings"))
        .child(
            row()
                .text_color(rgb(p.secondary))
                .child(div().flex_1().child("Metric"))
                .child(div().flex_1().child("Average"))
                .child(div().flex_1().child("Peak"))
                .child(div().flex_1().child("Observed")),
        )
        .children(
            [
                ("Efficiency", &t.efficiency, "%"),
                ("GPU utilization", &t.utilization, "%"),
                ("Memory used", &t.memory_mib, " MiB"),
                ("Temperature", &t.temperature_c, " °C"),
                ("Power", &t.power_w, " W"),
                ("Host CPU", &t.cpu, "%"),
            ]
            .into_iter()
            .map(|(title, m, u)| {
                let format = |n| {
                    if m.seconds == 0 {
                        "—".into()
                    } else {
                        format!("{}{u}", number(n))
                    }
                };
                row()
                    .child(div().flex_1().child(title))
                    .child(div().flex_1().child(format(m.mean)))
                    .child(div().flex_1().child(format(m.peak)))
                    .child(div().flex_1().child(format!("{} h", hours(m.seconds))))
            }),
        )
}

pub(super) fn render(app: &Fleetop, report: &Report, cx: &Context<Fleetop>) -> Div {
    let p = palette(cx);
    let t = &report.totals;
    let Some(first) = calendar::parse_day(&stats::date(report.range.start)) else {
        return div().child("No dates available");
    };
    let last = calendar::parse_day(&stats::date(report.range.end - 1)).unwrap_or(first);
    let days = ((last - first).whole_days() + 1).max(1) as usize;
    let mut body = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(dp(15.))
        .text_size(dp(13.))
        .child(summary(report, p, days));
    if report.view == View::Fleet {
        body = body.child(availability(report, app.stats.query.free_cards, p));
    } else {
        body = body.child(trend(report, first, days, cx));
    }
    if report.view == View::Monitoring {
        let (lifetime, unit) = bytes(report.lifetime_bytes as f64);
        body = body.child(
            div()
                .grid()
                .grid_cols(2)
                .gap(dp(15.))
                .child(breakdown(report, None, false, cx))
                .child(
                    panel(p)
                        .gap(dp(10.))
                        .child(heading("Monitoring"))
                        .child(format!(
                            "{} h observed · {} interruptions",
                            hours(t.observed_seconds),
                            t.interruptions
                        ))
                        .child(format!("All-time traffic · {} {unit}", number(lifetime)))
                        .when(report.legacy_bytes > 0, |d| {
                            let (n, u) = bytes(report.legacy_bytes as f64);
                            d.child(div().text_color(rgb(p.secondary)).child(format!(
                                "Includes {} {u} without dates or direction",
                                number(n)
                            )))
                        }),
                ),
        );
    } else {
        body = body
            .child(
                div()
                    .grid()
                    .grid_cols(2)
                    .gap(dp(15.))
                    .children([true, false].map(|by_model| breakdown(report, None, by_model, cx))),
            )
            .child(
                div()
                    .text_color(rgb(p.secondary))
                    .text_size(dp(12.))
                    .when(observed(t), |d| {
                        d.child(format!(
                            "{} GPU·h exclusive · {} GPU·h shared",
                            hours(t.exclusive_seconds),
                            hours(t.shared_seconds)
                        ))
                    })
                    .when(t.unknown_seconds > 0, |d| {
                        d.child(format!(" · {} GPU·h unknown", hours(t.unknown_seconds)))
                    }),
            );
        if report.view == View::Fleet {
            body = body
                .child(fleet_readings(t, p))
                .child(trend(report, first, days, cx));
        }
    }
    body
}

#[cfg(test)]
mod tests {
    use super::{Totals, Unit, View, change, measures};

    #[test]
    fn fleet_percentages_and_missing_energy_use_their_own_denominators() {
        let mut t = Totals {
            card_seconds: 10,
            idle_seconds: 30,
            unknown_seconds: 60,
            ..Totals::default()
        };
        t.utilization.mean = 40.;
        t.utilization.seconds = 10;
        let values = measures(View::Fleet).map(|(_, _, read)| read(&t));
        assert_eq!(values, [Some(0.25), Some(0.75), Some(40.), None]);
    }
    #[test]
    fn comparisons_distinguish_points_relative_change_and_missing_baselines() {
        assert_eq!(change(0.75, 0.5, Unit::Fraction), "+25.0 pp");
        assert_eq!(change(75., 50., Unit::Percent), "+25.0 pp");
        assert_eq!(change(75., 50., Unit::Hours), "+50.0%");
        assert_eq!(change(75., 0., Unit::Hours), "New");
        assert_eq!(change(7., 5., Unit::Count), "+2");
    }
}
