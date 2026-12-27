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

impl Statistics {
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
        self.day = None;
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
            self.load_stats(cx)
        } else {
            self.stats.request += 1;
            self.stats.report = None;
            self.stats.year = None;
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
            self.load_stats(cx)
        }
    }

    fn load_stats(&mut self, cx: &mut Context<Self>) {
        let s = &mut self.stats;
        s.request += 1;
        let request = s.request;
        s.loading = true;
        s.message = None;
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
            Ok::<_, std::io::Error>((Arc::new(report), year))
        });
        cx.spawn(async move |this, cx| {
            let result = reader.await;
            let _ = this.update(cx, |app, cx| {
                let s = &mut app.stats;
                if s.request != request {
                    return;
                }
                s.loading = false;
                s.updated = Some(Instant::now());
                match result {
                    Ok((report, year)) => {
                        s.report = Some(report);
                        s.year = year;
                    }
                    Err(e) => {
                        s.report = None;
                        s.year = None;
                        s.message = Some(e.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn stats_day(&mut self, day: String, cx: &mut Context<Self>) {
        let s = &mut self.stats;
        s.tab = Tab::Calendar;
        s.day = Some(day);
        if s.year.is_none() {
            self.load_stats(cx)
        } else {
            cx.notify()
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
        self.stats.explore(day, model, server, by_model);
        self.load_stats(cx);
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
        if let Some(report) = s.report.as_deref().filter(|r| r.view == s.query.view) {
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
    use super::{Period, Statistics, View};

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
