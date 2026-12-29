use super::*;
use fleetop_core::stats::{self, Period, Query, Report, Row, Totals, View};

use fleetop_core::daemon::NetworkUsage;
use gpui_kit::component::{
    Disableable, Sizable, WindowExt,
    button::{Button, ButtonVariants},
    input::{Input, InputState},
    menu::{DropdownMenu, PopupMenuItem},
    notification::Notification,
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

mod calendar;
mod controls;
mod explorer;
mod overview;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    #[default]
    Overview,
    Calendar,
    Explorer,
}

#[derive(Default)]
pub(crate) struct Statistics {
    pub(super) open: bool,
    query: Query,
    tab: Tab,
    day: Option<String>,
    options: stats::Options,
    report: Option<Arc<Report>>,
    year: Option<Arc<Report>>,
    calendar_scope: Option<Query>,
    leaderboard: Option<Query>,
    by_model: bool,
    expanded: Option<String>,
    sort: explorer::Sort,
    storage: bool,
    request: u64,
    updated: Option<Instant>,
    loading: bool,
    message: Option<String>,
}

type Reports = (Report, Option<Arc<Report>>);

impl Statistics {
    fn begin(&mut self, change: impl FnOnce(&mut Self)) -> u64 {
        let previous = self.query.clone();
        change(self);
        if self.query != previous || (self.tab == Tab::Calendar && self.year.is_none()) {
            self.report = None;
            self.year = None;
        } else if self.tab != Tab::Calendar {
            self.year = None;
        }
        self.request += 1;
        self.loading = true;
        self.message = None;
        self.request
    }

    fn finish(&mut self, request: u64, result: std::io::Result<Reports>) -> bool {
        if self.request != request {
            return false;
        }
        self.loading = false;
        self.updated = Some(Instant::now());
        match result {
            Ok((mut report, year)) => {
                // Filter choices span all history, so they survive a change of query.
                self.options = std::mem::take(&mut report.options);
                self.report = Some(Arc::new(report));
                self.year = year;
            }
            Err(e) => {
                self.report = None;
                self.year = None;
                self.message = Some(e.to_string());
            }
        }
        true
    }

    fn close(&mut self) {
        self.request += 1;
        self.loading = false;
        self.clear_reports();
    }

    fn clear_reports(&mut self) {
        self.options = Default::default();
        self.report = None;
        self.year = None;
    }

    fn reset(&mut self) {
        self.clear_reports();
        self.storage = false;
    }

    fn clear_filters(&mut self) {
        self.query.server = None;
        self.query.group = None;
        self.query.model = None;
        self.query.free_cards = 1;
        if self.leaderboard.is_none() {
            self.query.user = None;
        }
    }

    fn select_day(&mut self, day: String) -> bool {
        self.tab = Tab::Calendar;
        self.year = self
            .year
            .take()
            .filter(|year| stats::date(year.range.start).get(..4) == day.get(..4));
        self.day = Some(day);
        self.year.is_some() && !self.loading
    }

    fn select_tab(&mut self, tab: Tab) {
        if tab == Tab::Calendar {
            self.back_to_calendar();
        } else {
            self.tab = tab;
        }
    }

    fn explore(
        &mut self,
        day: Option<String>,
        model: Option<String>,
        server: Option<String>,
        by_model: bool,
    ) {
        if let Some(day) = day {
            self.calendar_scope = Some(self.query.clone());
            self.day = Some(day.clone());
            self.query.period = Period::Custom {
                from: day.clone(),
                to: day,
            };
            self.query.offset = 0;
        }
        if model.is_some() {
            self.query.model = model
        }
        if server.is_some() {
            self.query.server = server
        }
        self.tab = Tab::Explorer;
        self.by_model = by_model && self.query.model.is_none();
        self.expanded = None;
    }
    fn open_person(&mut self, login: String) {
        self.leaderboard = Some(self.query.clone());
        self.query.view = View::Me;
        self.query.user = Some(login);
        self.tab = Tab::Overview;
        self.day = None;
    }

    fn back_to_leaderboard(&mut self) {
        if let Some(query) = self.leaderboard.take() {
            self.query = query;
            self.tab = Tab::Overview;
            self.day = None;
            self.calendar_scope = None;
        }
    }

    fn has_context(&self) -> bool {
        self.leaderboard.is_some()
            || self.calendar_scope.is_some()
            || self.query.user.is_some()
            || self.query.server.is_some()
            || self.query.group.is_some()
            || self.query.model.is_some()
    }

    fn back_to_calendar(&mut self) {
        if let Some(query) = self.calendar_scope.take() {
            self.query = query;
        }
        self.tab = Tab::Calendar;
    }
    fn period(&mut self, period: Period, offset: i32) {
        if self.day.take().is_some() {
            self.year = None;
        }
        self.calendar_scope = None;
        self.query.period = period;
        self.query.offset = offset;
    }
    fn navigate(&mut self, view: View) {
        self.leaderboard = None;
        self.calendar_scope = None;
        self.day = None;
        self.query.view = view;
        self.query.user = None;
        if view == View::Monitoring {
            self.query.model = None;
        }
        self.tab = Tab::Overview;
        self.by_model = false;
        self.expanded = None;
        self.sort = Default::default();
        self.storage = false;
    }
}

impl Fleetop {
    pub(super) fn toggle_stats(&mut self, cx: &mut Context<Self>) {
        self.stats.open = !self.stats.open;
        if self.stats.open {
            self.update_stats(cx, |_| {})
        } else {
            self.stats.close();
            cx.notify();
        }
    }

    pub(crate) fn refresh_stats(&mut self, cx: &mut Context<Self>) {
        if self.stats.open
            && !self.stats.loading
            && self
                .stats
                .updated
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(10))
        {
            self.update_stats(cx, |_| {})
        }
    }

    fn update_stats(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Statistics)) {
        let s = &mut self.stats;
        let request = s.begin(change);
        let query = s.query.clone();
        let calendar = s.tab == Tab::Calendar;
        let day = s.day.clone();
        let reader = cx.background_executor().spawn(async move {
            let report = stats::query(&query)?;
            let year = if calendar {
                let day = day
                    .unwrap_or_else(|| stats::date((report.range.end - 1).max(report.range.start)));
                let year = &day[..4];
                let period = Period::Custom {
                    from: format!("{year}-01-01"),
                    to: format!("{year}-12-31"),
                };
                Some(Arc::new(stats::query(&Query {
                    period,
                    offset: 0,
                    ..query
                })?))
            } else {
                None
            };
            Ok((report, year))
        });
        cx.spawn(async move |this, cx| {
            let result = reader.await;
            let _ = this.update(cx, |app, cx| {
                if app.stats.finish(request, result) {
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn stats_day(&mut self, day: String, cx: &mut Context<Self>) {
        if self.stats.select_day(day) {
            cx.notify()
        } else {
            self.update_stats(cx, |_| {})
        }
    }
    fn stats_explore(
        &mut self,
        day: Option<String>,
        model: Option<String>,
        server: Option<String>,
        by_model: bool,
        cx: &mut Context<Self>,
    ) {
        self.update_stats(cx, |s| s.explore(day, model, server, by_model));
    }

    pub(super) fn statistics(&self, width: f32, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let s = &self.stats;
        let narrow = width < 850.;
        let mut body = div()
            .flex()
            .flex_col()
            .gap(dp(12.))
            .p(dp(22.))
            .min_w(dp(710.))
            .w_full();
        if let Some(msg) = &s.message {
            body = body.child(div().text_color(rgb(p.secondary)).child(msg.clone()));
        }
        if let Some(report) = s.report.as_deref() {
            if narrow && report.totals.history_truncated {
                body = body.child(
                    div()
                        .text_color(rgb(p.secondary))
                        .child(controls::TRUNCATED),
                );
            }
            body = body.children(controls::context(self, report, cx));
            let page = if report.view == View::Leaderboard || s.tab == Tab::Explorer {
                explorer::render(self, report, cx)
            } else if s.tab == Tab::Calendar {
                calendar::render(self, report, cx)
            } else {
                overview::render(self, report, cx)
            };
            let key = format!(
                "stats-{:?}-{:?}-{}",
                s.tab, s.query.view, report.range.start
            );
            body = body.child(page.with_animation(
                SharedString::from(key),
                Animation::new(Duration::from_millis(160)),
                |el, t| el.opacity(0.72 + 0.28 * t),
            ));
        } else if s.loading {
            body = body.child("Loading statistics…");
        }
        let content = div()
            .id("stats-scroll")
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_scroll()
            .child(body);
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(p.bg))
            .child(controls::header(self, narrow, cx))
            .child(
                row()
                    .items_stretch()
                    .min_h_0()
                    .flex_1()
                    .child(controls::sidebar(self, narrow, cx))
                    .child(content),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Arc, Period, Report, Row, Statistics, Totals, View, stats};

    fn report(model: &str) -> Report {
        Report {
            view: View::Me,
            range: stats::Range {
                start: stats::day_start("2025-01-01").unwrap(),
                end: stats::day_start("2026-01-01").unwrap(),
            },
            models: vec![Row {
                name: model.into(),
                ..Default::default()
            }],
            hourly: vec![],
            totals: Totals::default(),
            previous: None,
            year_ago: None,
            days: Default::default(),
            servers: vec![],
            users: vec![],
            availability: vec![],
            options: Default::default(),
            path: Default::default(),
            size: 0,
            since: None,
            lifetime_bytes: 0,
            legacy_bytes: 0,
        }
    }

    #[test]
    fn calendar_reuses_only_the_current_query_and_year() {
        let mut s = Statistics::default();
        assert!(!s.select_day("2025-02-04".into()));
        let first = s.begin(|_| {});
        s.finish(first, Ok((report("A"), Some(Arc::new(report("A"))))));
        assert!(s.select_day("2025-03-10".into()));
        let refresh = s.begin(|_| {});
        assert!(s.report.is_some() && s.year.is_some());
        s.begin(|s| s.query.group = Some("Lab".into()));
        assert!(s.report.is_none() && s.year.is_none());
        assert!(!s.finish(refresh, Ok((report("A"), Some(Arc::new(report("A")))))));
        assert!(!s.select_day("2025-02-05".into()));
        let next = s.begin(|_| {});
        s.finish(next, Ok((report("B"), Some(Arc::new(report("B"))))));
        assert!(!s.select_day("2024-12-31".into()));
    }

    #[test]
    fn model_changes_never_show_another_models_results() {
        let mut s = Statistics::default();
        let select = |model: &'static str| {
            move |s: &mut Statistics| s.explore(None, Some(model.into()), None, false)
        };
        let a = s.begin(select("A"));
        s.finish(a, Ok((report("A"), None)));
        let b = s.begin(select("B"));
        assert_eq!(s.query.model.as_deref(), Some("B"));
        assert!(s.report.is_none() && s.loading);
        let c = s.begin(select("C"));
        assert!(s.report.is_none() && s.loading);
        assert!(s.finish(c, Ok((report("C"), None))));
        assert!(!s.finish(b, Ok((report("B"), None))));
        assert_eq!(s.query.model.as_deref(), Some("C"));
        assert_eq!(s.report.as_ref().unwrap().models[0].name, "C");
        assert!(!s.loading);
    }

    #[test]
    fn my_activity_keeps_the_return_to_an_unfiltered_leaderboard() {
        let mut s = Statistics::default();
        s.navigate(View::Leaderboard);
        s.period(Period::Week, -1);
        let original = s.query.clone();
        s.open_person("lee".into());
        s.query.user = None;
        s.period(Period::Today, 0);
        assert!(s.has_context());
        s.back_to_leaderboard();
        assert_eq!(s.query, original);
        assert!(!s.has_context());
    }

    #[test]
    fn day_model_drilldown_keeps_the_person_and_restores_calendar_scope() {
        let mut s = Statistics::default();
        s.query.user = Some("alice".into());
        s.query.group = Some("Lab".into());
        let original = s.query.clone();
        s.explore(
            Some("2026-12-23".into()),
            Some("RTX A5000".into()),
            None,
            false,
        );
        assert_eq!(s.query.user.as_deref(), Some("alice"));
        assert_eq!(s.query.model.as_deref(), Some("RTX A5000"));
        assert!(matches!(&s.query.period,Period::Custom{from,to} if from=="2026-12-23"&&from==to));
        s.back_to_calendar();
        assert_eq!(s.query, original);
        assert_eq!(s.day.as_deref(), Some("2026-12-23"));
    }
}
