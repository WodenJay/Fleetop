use super::overview::{breakdown, heading, hours, panel, scale_key};
use super::*;
use gpui_kit::component::tooltip::Tooltip;
use time::Date;

pub(super) const WEEK: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

pub(super) fn parse_day(iso: &str) -> Option<Date> {
    let mut parts = iso.split('-');
    Date::from_calendar_date(
        parts.next()?.parse().ok()?,
        parts.next()?.parse::<u8>().ok()?.try_into().ok()?,
        parts.next()?.parse().ok()?,
    )
    .ok()
}

fn intensity(fleet: bool, t: &Totals, peak: u64) -> Option<f32> {
    if fleet {
        t.occupancy().map(|v| (1. - v) as f32)
    } else {
        (t.observed_seconds > 0 || t.card_seconds > 0)
            .then(|| t.card_seconds as f32 / peak.max(1) as f32)
    }
}

struct Calendar<'a> {
    report: &'a Report,
    selected: Date,
    today: Date,
    peak: u64,
    fleet: bool,
    accent: u32,
    p: Colors,
}

pub(super) fn render(app: &Fleetop, report: &Report, cx: &Context<Fleetop>) -> Div {
    let p = palette(cx);
    let end = stats::date((report.range.end - 1).max(report.range.start));
    let Some(selected) = app
        .stats
        .day
        .as_deref()
        .and_then(parse_day)
        .or_else(|| parse_day(&end))
    else {
        return div().child("No date selected");
    };
    let report = app.stats.year.as_deref().unwrap_or(report);
    let today = stats::date(time::OffsetDateTime::now_utc().unix_timestamp());
    let fleet = report.view == View::Fleet;
    let cal = Calendar {
        report,
        selected,
        today: parse_day(&today).unwrap_or(selected),
        peak: report
            .days
            .values()
            .map(|d| d.card_seconds)
            .max()
            .unwrap_or_default(),
        fleet,
        accent: if fleet { p.users[0] } else { p.mine },
        p,
    };
    div()
        .flex()
        .flex_col()
        .gap(dp(15.))
        .w_full()
        .child(cal.year(cx))
        .child(
            row()
                .items_start()
                .gap(dp(16.))
                .child(cal.month(cx))
                .child(cal.details(cx)),
        )
}

impl Calendar<'_> {
    fn cell(&self, date: Date, small: bool, cx: &Context<Fleetop>) -> Stateful<Div> {
        let p = self.p;
        let iso = date.to_string();
        let t = self.report.days.get(&iso);
        let value = t.and_then(|t| intensity(self.fleet, t, self.peak));
        let label = match (value, t) {
            (Some(v), _) if self.fleet => format!("{:.0}%", 100. * v),
            (Some(_), Some(t)) => format!("{} h", hours(t.card_seconds)),
            _ => "—".into(),
        };
        let active = date == self.selected;
        let future = date > self.today;
        let accent = self.accent;
        let tip = match value {
            None => format!("{iso} · No observations"),
            Some(_) => format!(
                "{iso} · {label} {}",
                if self.fleet { "free" } else { "of card time" }
            ),
        };
        div()
            .id((
                if small { "year-day" } else { "month-day" },
                date.ordinal() as usize,
            ))
            .rounded(dp(if small { 3. } else { 6. }))
            .border_1()
            .border_color(rgb(if small { p.text } else { accent }).opacity(if active {
                1.
            } else {
                0.
            }))
            .bg(value.map_or(rgb(p.raised), |v| {
                rgb(p.panel).blend(rgb(accent).opacity(if active && !small {
                    0.12
                } else if small {
                    0.1 + 0.9 * v
                } else {
                    0.07 + 0.34 * v
                }))
            }))
            .when(small, |d| d.h(dp(10.)).flex_1())
            .when(!small, |d| {
                d.flex()
                    .flex_col()
                    .justify_between()
                    .h(dp(48.))
                    .px(dp(7.))
                    .py(dp(4.))
                    .min_w_0()
                    .text_size(dp(11.5))
                    .line_height(dp(15.))
                    .text_color(rgb(if active { accent } else { p.text }))
                    .child(date.day().to_string())
                    .when(!future, |d| {
                        d.child(
                            div()
                                .text_right()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(label),
                        )
                    })
            })
            .when(future, |d| d.opacity(0.3))
            .when(!future, |d| {
                d.cursor_pointer()
                    .hover(move |s| s.border_color(rgb(p.text)))
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .on_click(cx.listener(move |app, _, _, cx| app.stats_day(iso.clone(), cx)))
            })
    }

    fn year(&self, cx: &Context<Fleetop>) -> Div {
        let p = self.p;
        let year = self.selected.year();
        let first = Date::from_ordinal_date(year, 1).unwrap();
        let offset = first.weekday().number_days_from_monday() as usize;
        let columns = (offset + time::util::days_in_year(year) as usize).div_ceil(7);
        let title = if self.fleet {
            format!("{year} availability")
        } else {
            format!("{year} activity")
        };
        let detail = if self.fleet {
            "Free cards".into()
        } else {
            format!(
                "{} active day{}",
                self.report.totals.active_days,
                if self.report.totals.active_days == 1 {
                    ""
                } else {
                    "s"
                }
            )
        };
        panel(p)
            .gap(dp(12.))
            .child(
                row()
                    .justify_between()
                    .child(
                        row().gap(dp(10.)).child(heading(title)).child(
                            div()
                                .text_size(dp(12.))
                                .text_color(rgb(p.secondary))
                                .child(detail),
                        ),
                    )
                    .child(scale_key(self.accent, p)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(dp(5.))
                    .text_size(dp(11.))
                    .line_height(dp(12.))
                    .text_color(rgb(p.secondary))
                    .child(div().ml(dp(34.)).grid().grid_cols(12).children(MONTHS))
                    .children(WEEK.iter().enumerate().map(|(i, &name)| {
                        row()
                            .gap(dp(3.))
                            .child(div().w(dp(31.)).child(if i % 2 == 0 { name } else { "" }))
                            .children((0..columns).map(|col| {
                                let n = (col * 7 + i + 1).saturating_sub(offset);
                                match Date::from_ordinal_date(year, n as u16) {
                                    Ok(date) => self.cell(date, true, cx).into_any_element(),
                                    Err(_) => div().flex_1().into_any_element(),
                                }
                            }))
                    })),
            )
    }

    fn month(&self, cx: &Context<Fleetop>) -> Div {
        let p = self.p;
        let first = self.selected.replace_day(1).unwrap();
        let offset = first.weekday().number_days_from_monday();
        let mut sum = Totals::default();
        let mut cells = div()
            .grid()
            .grid_cols(7)
            .gap(dp(5.))
            .children((0..offset).map(|_| div()));
        for day in 1..=31 {
            let Ok(date) = first.replace_day(day) else {
                break;
            };
            if let Some(t) = self.report.days.get(&date.to_string()) {
                sum.card_seconds += t.card_seconds;
                sum.idle_seconds += t.idle_seconds;
                sum.seconds += t.seconds;
                sum.observed_seconds += t.observed_seconds;
            }
            cells = cells.child(self.cell(date, false, cx));
        }
        let detail = if self.fleet {
            sum.occupancy().map_or_else(
                || "No observations".into(),
                |v| format!("{:.1}% free", 100. * (1. - v)),
            )
        } else if sum.observed_seconds == 0 && sum.card_seconds == 0 {
            "No observations".into()
        } else {
            format!(
                "{} card·h · {} h of use",
                hours(sum.card_seconds),
                hours(sum.seconds)
            )
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(dp(8.))
            .text_size(dp(11.5))
            .text_color(rgb(p.secondary))
            .child(
                row()
                    .justify_between()
                    .mb(dp(5.))
                    .gap(dp(8.))
                    .child(
                        heading(format!("{} {}", first.month(), first.year()))
                            .text_color(rgb(p.text)),
                    )
                    .child(div().truncate().text_size(dp(13.)).child(detail)),
            )
            .child(
                div()
                    .grid()
                    .grid_cols(7)
                    .gap(dp(5.))
                    .children(WEEK.map(|name| div().text_center().child(name))),
            )
            .child(cells)
            .child(if self.fleet {
                "Free cards · Select a day for details"
            } else {
                "Daily card-hours · Select a day for details"
            })
    }

    fn details(&self, cx: &Context<Fleetop>) -> Div {
        let p = self.p;
        let date = self.selected;
        let iso = date.to_string();
        let day = self.report.days.get(&iso);
        let title = format!(
            "{}, {} {}",
            date.weekday(),
            MONTHS[date.month() as usize - 1],
            date.day()
        );
        let mut detail = panel(p)
            .w(relative(0.38))
            .min_w(dp(245.))
            .gap(dp(8.))
            .child(
                row()
                    .justify_between()
                    .child(heading(title))
                    .child(dot(self.accent)),
            );
        if let Some(t) =
            day.filter(|t| t.observed_seconds > 0 || t.card_seconds + t.idle_seconds > 0)
        {
            let sub = if self.fleet {
                t.occupancy().map_or_else(
                    || "Free share unavailable".into(),
                    |v| format!("{:.1}% free · {} cards at peak", (1. - v) * 100., t.peak),
                )
            } else {
                format!("{} h of use · {} cards at peak", hours(t.seconds), t.peak)
            };
            detail = detail
                .child(
                    row()
                        .gap(dp(5.))
                        .child(
                            div()
                                .text_size(dp(22.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(hours(t.card_seconds)),
                        )
                        .child(div().text_color(rgb(p.secondary)).child("card·h")),
                )
                .child(
                    div()
                        .text_size(dp(12.))
                        .text_color(rgb(p.secondary))
                        .child(sub),
                )
                .children([true, false].map(|model| {
                    breakdown(self.report, Some(&iso), model, cx)
                        .border_t_1()
                        .border_color(rgb(p.line))
                        .pt(dp(7.))
                }));
        } else {
            detail = detail.child(
                div()
                    .text_color(rgb(p.secondary))
                    .child("No observations for this day"),
            );
        }
        detail.child(
            row()
                .justify_center()
                .pt(dp(8.))
                .border_t_1()
                .border_color(rgb(p.line))
                .id("explore-day")
                .cursor_pointer()
                .text_color(rgb(p.mine))
                .hover(move |s| s.text_color(rgb(p.text)))
                .child("Explore this day")
                .child(Icon::new(IconName::ChevronRight).size(dp(13.)))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.stats_explore(Some(iso.clone()), None, None, false, cx)
                })),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Totals, intensity};
    #[test]
    fn free_share_excludes_unknown_time_and_preserves_missing_days() {
        let mut day = Totals {
            unknown_seconds: 80,
            ..Totals::default()
        };
        assert_eq!(intensity(true, &day, 1), None);
        day.card_seconds = 15;
        assert_eq!(intensity(true, &day, 1), Some(0.));
        day.idle_seconds = 5;
        assert_eq!(intensity(true, &day, 1), Some(0.25));
        assert_eq!(intensity(false, &day, 30), Some(0.5));
        day.card_seconds = 0;
        day.observed_seconds = 80;
        assert_eq!(intensity(false, &day, 0), Some(0.));
    }
}
