use super::*;

pub(super) fn header(app: &Fleetop, narrow: bool, cx: &Context<Fleetop>) -> Div {
    let s = &app.stats;
    let p = palette(cx);
    let tabs = [
        (Tab::Overview, "Overview", IconName::LayoutGrid),
        (Tab::Calendar, "Calendar", IconName::Calendar),
        (Tab::Explorer, "Explorer", IconName::Table),
    ];
    let mut bar = row()
        .gap(dp(10.))
        .flex_wrap()
        .flex_shrink_0()
        .px(dp(18.))
        .py(dp(12.))
        .border_b_1()
        .border_color(rgb(p.line))
        .child(
            Button::new("stats-close")
                .small()
                .ghost()
                .icon(Icon::new(IconName::ArrowLeft))
                .tooltip("Back to dashboard (Esc)")
                .on_click(cx.listener(|app, _, _, cx| app.toggle_stats(cx))),
        )
        .when(!narrow, |bar| {
            bar.child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(dp(20.))
                    .child("Statistics"),
            )
        });
    if s.query.view != View::Leaderboard {
        bar = bar.child(
            row()
                .border_1()
                .border_color(rgb(p.line))
                .rounded(dp(8.))
                .p(dp(2.))
                .children(
                    tabs.into_iter()
                        .filter(|(tab, _, _)| {
                            s.query.view != View::Monitoring || *tab != Tab::Calendar
                        })
                        .map(|(tab, title, icon)| {
                            Button::new(title)
                                .small()
                                .ghost()
                                .icon(Icon::new(icon))
                                .when(narrow, |b| b.tooltip(title))
                                .when(!narrow, |b| b.label(title))
                                .when(tab == s.tab, |b| b.bg(rgb(p.mine).opacity(0.16)))
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    if tab == Tab::Calendar {
                                        app.stats.back_to_calendar()
                                    } else {
                                        app.stats.tab = tab
                                    }
                                    app.load_stats(cx)
                                }))
                        }),
                ),
        );
    }
    let view = cx.weak_entity();
    let options = s
        .report
        .as_ref()
        .map(|r| r.options.clone())
        .unwrap_or_default();
    let q = &s.query;
    let selected = [
        q.server.as_ref(),
        q.model.as_ref(),
        q.group.as_ref(),
        q.user.as_ref(),
    ]
    .into_iter()
    .flatten()
    .cloned()
    .collect::<Vec<_>>();
    let label = match selected.len() {
        0 => "Filters".into(),
        1 => selected[0].clone(),
        n => format!("{n} filters"),
    };
    let monitoring = q.view == View::Monitoring;
    let choose_user = matches!(q.view, View::Leaderboard | View::Me);
    let fleet = q.view == View::Fleet;
    let filters = Button::new("stats-filter")
        .small()
        .icon(Icon::new(IconName::ListFilter))
        .when(!narrow, |b| b.label(label))
        .dropdown_menu(move |mut menu, _, _| {
            let clear = view.clone();
            menu = menu
                .scrollable(true)
                .item(
                    PopupMenuItem::new("Clear filters").on_click(move |_, _, cx| {
                        let _ = clear.update(cx, |app, cx| {
                            let q = &mut app.stats.query;
                            q.server = None;
                            q.group = None;
                            q.model = None;
                            q.free_cards = 1;
                            if app.stats.leaderboard.is_none() {
                                q.user = None;
                            }
                            app.load_stats(cx)
                        });
                    }),
                );
            for (title, choices) in [
                ("Host", &options.servers),
                ("Group", &options.groups),
                ("Model", &options.models),
                ("User", &options.users),
            ] {
                if choices.is_empty()
                    || title == "Model" && monitoring
                    || title == "User" && !choose_user
                {
                    continue;
                }
                menu = menu.separator().label(title);
                for value in std::iter::once(None).chain(choices.iter().map(Some)) {
                    let target = view.clone();
                    let value = value.cloned();
                    menu = menu.item(
                        PopupMenuItem::new(
                            value
                                .clone()
                                .unwrap_or_else(|| format!("All {}s", title.to_lowercase())),
                        )
                        .on_click(move |_, _, cx| {
                            let _ = target.update(cx, |app, cx| {
                                let q = &mut app.stats.query;
                                match title {
                                    "Host" => q.server = value.clone(),
                                    "Group" => q.group = value.clone(),
                                    "Model" => q.model = value.clone(),
                                    _ => q.user = value.clone(),
                                }
                                app.load_stats(cx)
                            });
                        }),
                    );
                }
            }
            if fleet {
                menu = menu.separator().label("Availability");
                for n in 1..=options.max_devices.max(1) as u32 {
                    let target = view.clone();
                    menu = menu.item(PopupMenuItem::new(format!("At least {n} free")).on_click(
                        move |_, _, cx| {
                            let _ = target.update(cx, |app, cx| {
                                app.stats.query.free_cards = n;
                                app.load_stats(cx);
                            });
                        },
                    ));
                }
            }
            menu
        })
        .anchor(Anchor::TopRight);
    let view = cx.weak_entity();
    let export = Button::new("stats-export")
        .small()
        .icon(Icon::new(IconName::Download))
        .when(!narrow, |b| b.label("Export"))
        .disabled(s.loading || s.report.is_none())
        .dropdown_menu(move |mut menu, _, _| {
            for format in ["CSV", "JSON"] {
                let target = view.clone();
                menu = menu.item(PopupMenuItem::new(format).on_click(move |_, _, cx| {
                    let _ = target.update(cx, |app, cx| app.export_stats(format, cx));
                }));
            }
            menu
        })
        .anchor(Anchor::TopRight);
    bar.child(div().flex_1())
        .child(filters)
        .child(period(s, narrow, cx))
        .child(export)
}

fn period(s: &Statistics, narrow: bool, cx: &Context<Fleetop>) -> Div {
    let range = s.report.as_ref().map(|r| r.range);
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let start = stats::date(range.map_or(now, |r| r.start));
    let end = stats::date(range.map_or(now, |r| (r.end - 1).max(r.start)));
    let label = match s.query.period {
        Period::All => "All time".into(),
        Period::Month | Period::LastMonth => calendar::parse_day(&start)
            .map(|d| format!("{} {}", d.month(), d.year()))
            .unwrap_or_default(),
        Period::Year | Period::LastYear => start[..4].to_string(),
        _ if start == end => start.clone(),
        _ => format!("{start} – {end}"),
    };
    let latest = end == stats::date(now);
    let nav = |delta: i32, icon| {
        let disabled = s.query.period == Period::All || delta > 0 && latest;
        Button::new(if delta < 0 { "earlier" } else { "later" })
            .small()
            .ghost()
            .disabled(disabled)
            .icon(Icon::new(icon))
            .on_click(cx.listener(move |app, _, _, cx| {
                let q = &app.stats.query;
                app.stats.period(q.period.clone(), q.offset + delta);
                app.load_stats(cx)
            }))
    };
    let view = cx.weak_entity();
    let menu = Button::new("stats-period")
        .small()
        .ghost()
        .icon(Icon::new(IconName::CalendarDays))
        .when(!narrow, |b| b.label(label.clone()))
        .when(narrow, |b| b.tooltip(label.clone()))
        .dropdown_menu(move |mut menu, _, _| {
            for (name, choice) in [
                ("Today", Period::Today),
                ("Yesterday", Period::Yesterday),
                ("This week", Period::Week),
                ("Last week", Period::LastWeek),
                ("This month", Period::Month),
                ("Last month", Period::LastMonth),
                ("This year", Period::Year),
                ("Last year", Period::LastYear),
                ("All time", Period::All),
            ] {
                let target = view.clone();
                menu = menu.item(PopupMenuItem::new(name).on_click(move |_, _, cx| {
                    let _ = target.update(cx, |app, cx| {
                        app.stats.period(choice.clone(), 0);
                        app.load_stats(cx)
                    });
                }));
            }
            let view = view.clone();
            let dates = [start.clone(), end.clone()];
            menu.separator()
                .item(
                    PopupMenuItem::new("Custom dates…").on_click(move |_, window, cx| {
                        let target = view.clone();
                        let fields = dates.clone().map(|date| {
                            cx.new(|cx| InputState::new(window, cx).default_value(date))
                        });
                        window.open_alert_dialog(cx, move |dialog, _, _| {
                            let inputs = fields.clone();
                            let target = target.clone();
                            dialog
                                .title("Custom dates")
                                .description("First and last day, YYYY-MM-DD")
                                .child(Input::new(&fields[0]))
                                .child(Input::new(&fields[1]))
                                .show_cancel(true)
                                .ok_text("Apply")
                                .on_ok(move |_, window, cx| {
                                    let [from, to] = inputs
                                        .each_ref()
                                        .map(|i| i.read(cx).value().trim().to_string());
                                    if stats::day_start(&from).is_err()
                                        || stats::day_start(&to).is_err()
                                        || from > to
                                        || from
                                            > stats::date(
                                                time::OffsetDateTime::now_utc().unix_timestamp(),
                                            )
                                    {
                                        window.push_notification(
                                        Notification::error(
                                            "Choose a valid date range starting today or earlier.",
                                        ),
                                        cx,
                                    );
                                        return false;
                                    }
                                    let _ = target.update(cx, |app, cx| {
                                        app.stats.period(Period::Custom { from, to }, 0);
                                        app.load_stats(cx);
                                    });
                                    true
                                })
                        });
                    }),
                )
        })
        .anchor(Anchor::TopRight);
    row()
        .border_1()
        .border_color(rgb(palette(cx).line))
        .rounded(dp(7.))
        .child(nav(-1, IconName::ChevronLeft))
        .child(menu)
        .child(nav(1, IconName::ChevronRight))
}

pub(super) fn sidebar(app: &Fleetop, narrow: bool, cx: &Context<Fleetop>) -> Div {
    let s = &app.stats;
    let p = palette(cx);
    let current = if s.leaderboard.is_some() {
        View::Leaderboard
    } else {
        s.query.view
    };
    let nav = [
        (View::Me, "Me", IconName::User),
        (View::Fleet, "Fleet", IconName::Server),
        (View::Leaderboard, "Leaderboard", IconName::Trophy),
        (View::Monitoring, "Monitoring", IconName::Activity),
    ];
    div()
        .flex()
        .flex_col()
        .gap(dp(4.))
        .w(dp(if narrow { 58. } else { 182. }))
        .flex_shrink_0()
        .px(dp(10.))
        .py(dp(16.))
        .border_r_1()
        .border_color(rgb(p.line))
        .children(nav.into_iter().map(|(view, title, icon)| {
            row()
                .id(title)
                .h(dp(36.))
                .gap(dp(11.))
                .px(dp(11.))
                .rounded(dp(6.))
                .cursor_pointer()
                .text_color(rgb(p.secondary))
                .hover(move |d| d.bg(rgb(p.hover)))
                .when(view == current, |d| {
                    d.bg(rgb(p.mine).opacity(0.16))
                        .text_color(rgb(p.text))
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .child(Icon::new(icon).size(dp(16.)))
                .when(!narrow, |d| d.child(title))
                .when(narrow, |d| {
                    d.tooltip(move |w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(title).build(w, cx)
                    })
                })
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.stats.navigate(view);
                    app.load_stats(cx)
                }))
        }))
        .child(div().flex_1())
        .when_some(s.report.as_ref(), |d, r| {
            let coverage = (r.totals.coverage * 100.).min(100.);
            d.when(!narrow, |d| {
                d.child(
                    div()
                        .px(dp(10.))
                        .text_size(dp(12.))
                        .text_color(rgb(p.secondary))
                        .child(row().justify_between().child("Coverage").child(
                            if coverage > 0. && coverage < 0.1 {
                                "<0.1%".into()
                            } else {
                                format!("{coverage:.1}%")
                            },
                        ))
                        .child(
                            div()
                                .my(dp(8.))
                                .h(dp(4.))
                                .rounded_full()
                                .bg(rgb(p.line))
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(coverage as f32 / 100.))
                                        .rounded_full()
                                        .bg(rgb(p.online)),
                                ),
                        )
                        .when(coverage < 99.95, |d| d.child("Incomplete history")),
                )
            })
            .child(
                Button::new("stats-storage")
                    .small()
                    .ghost()
                    .icon(Icon::new(IconName::HardDrive))
                    .tooltip("Statistics storage")
                    .when(!narrow, |b| {
                        b.label(NetworkUsage { bytes: r.size }.to_string())
                    })
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.stats.storage = !app.stats.storage;
                        cx.notify()
                    })),
            )
            .when(!narrow, |d| {
                d.when_some(r.since.as_ref(), |d, day| {
                    d.child(
                        div()
                            .px(dp(10.))
                            .text_size(dp(12.))
                            .text_color(rgb(p.secondary))
                            .child(format!("Since {day}")),
                    )
                })
            })
        })
}

pub(super) fn context(app: &Fleetop, r: &Report, cx: &Context<Fleetop>) -> Option<Div> {
    let s = &app.stats;
    let p = palette(cx);
    let q = &s.query;
    let mut extra = div().flex().flex_col().gap(dp(9.));
    if s.storage {
        extra = extra.child(storage(r, cx));
    }
    let mut links = row().gap(dp(10.)).flex_wrap();
    if let Some(user) = &q.user {
        links = links.child(overview::heading(user.clone()));
    }
    if s.leaderboard.is_some() {
        links = links.child(
            Button::new("stats-back-ranks")
                .small()
                .ghost()
                .label("Back to leaderboard")
                .on_click(cx.listener(|app, _, _, cx| {
                    if let Some(q) = app.stats.leaderboard.take() {
                        app.stats.query = q;
                        app.stats.tab = Tab::Overview;
                        app.stats.calendar_scope = None;
                        app.load_stats(cx);
                    }
                })),
        );
    }
    if s.calendar_scope.is_some() && q.view != View::Monitoring {
        links = links.child(
            Button::new("stats-back-day")
                .small()
                .ghost()
                .label("Back to calendar")
                .on_click(cx.listener(|app, _, _, cx| {
                    app.stats.back_to_calendar();
                    app.load_stats(cx)
                })),
        );
    }
    let filters = [q.server.as_ref(), q.group.as_ref(), q.model.as_ref()];
    for value in filters.into_iter().flatten() {
        links = links.child(div().text_color(rgb(p.mine)).child(value.clone()));
    }
    if q.user.is_some() || s.calendar_scope.is_some() || filters.iter().any(|v| v.is_some()) {
        extra = extra.child(links)
    } else if !s.storage {
        return None;
    }
    Some(extra)
}

fn storage(report: &Report, cx: &Context<Fleetop>) -> Div {
    let open = Button::new("open-folder")
        .small()
        .label("Open folder")
        .on_click(|_, window, cx| {
            if stats::open_folder().is_err() {
                window.push_notification(Notification::error("Could not open the folder."), cx);
            }
        });
    let reset=Button::new("stats-reset").small().label("Clear all statistics…")
 .on_click(cx.listener(|_,_,window,cx|{
     let target=cx.weak_entity();
     window.open_alert_dialog(cx,move|dialog,_,_|{
         let target=target.clone();
         dialog.title("Clear all statistics?")
         .description("Permanently delete all usage history and monitoring traffic for every host.")
         .show_cancel(true).ok_text("Clear all")
         .on_ok(move|_,window,cx|{
             if stats::reset().is_err(){
                 window.push_notification(Notification::error("Could not clear statistics. Try again."),cx);
                 return false
             }
             let _=target.update(cx,|app,cx|{
                 app.stats.report=None;app.stats.year=None;app.stats.storage=false;
                 app.load_stats(cx)
             });
             true
         })
     });
 }));
    overview::panel(palette(cx))
        .gap(dp(8.))
        .child(overview::heading("Statistics storage"))
        .child(report.path.display().to_string())
        .child(row().gap(dp(8.)).child(open).child(reset))
}

impl Fleetop {
    fn export_stats(&mut self, format: &'static str, cx: &mut Context<Self>) {
        let Some(report) = self.stats.report.clone() else {
            return;
        };
        let filename = format!(
            "fleetop-{}.{}",
            stats::date(report.range.start),
            format.to_lowercase()
        );
        let prompt =
            cx.prompt_for_new_path(&std::env::home_dir().unwrap_or_default(), Some(&filename));
        cx.spawn(async move |this, cx| {
            let result = match prompt.await {
                Ok(Ok(Some(path))) => {
                    cx.background_spawn(async move {
                        let bytes = if format == "CSV" {
                            report.csv().into_bytes()
                        } else {
                            serde_json::to_vec_pretty(&report)?
                        };
                        std::fs::write(&path, bytes).map(|_| format!("Saved {}", path.display()))
                    })
                    .await
                }
                Ok(Ok(None)) => return,
                _ => Err(std::io::Error::other(
                    "Could not choose an export location.",
                )),
            };
            let _ = this.update(cx, |app, cx| {
                app.stats.message = Some(result.unwrap_or_else(|e| e.to_string()));
                cx.notify();
            });
        })
        .detach();
    }
}
