use super::*;
use crate::model::{Allocation, Gpu, Snapshot};

fn host(alias: &str, model: &str, n: usize, users: &[&str]) -> Snapshot {
    Snapshot {
        alias: alias.into(),
        ssh_user: "lee".into(),
        gpus: (0..n)
            .map(|i| {
                let mut g = Gpu {
                    index: i.to_string(),
                    model: model.into(),
                    has_jobs: !users.is_empty(),
                    processes_complete: true,
                    allocations: users
                        .iter()
                        .map(|u| Allocation {
                            user: u.to_string(),
                            mib: None,
                        })
                        .collect(),
                    ..Default::default()
                };
                g.id.physical = i.to_string();
                g
            })
            .collect(),
        ..Default::default()
    }
}

#[test]
fn a_week_of_eight_card_statistics_stays_compact_and_reopens() -> anyhow::Result<()> {
    let home = tempfile::tempdir()?;
    let path = home.path().join("statistics.sqlite");
    let store = Store::open(&path)?;
    let start = day_start("2026-12-01").unwrap();
    let end = start + 7 * 86400;
    let mut sample = host("train", "A100", 8, &["lee"]);
    for gpu in &mut sample.gpus {
        gpu.power_w = Some(123.25);
    }
    store.record(&sample, "Lab", start, end)?;
    drop(store);
    assert!(path.metadata()?.len() < 128 * 1024);
    let report = Store::open(&path)?.report(
        &Query {
            view: View::Fleet,
            model: Some("A100".into()),
            period: Period::All,
            ..Default::default()
        },
        end,
        &[],
    )?;
    assert_eq!(report.totals.card_seconds, 8 * 7 * 86400);
    assert_eq!(report.totals.power_w.mean, 123.25);
    Ok(())
}

#[test]
fn an_unknown_format_is_not_opened_for_recording() -> anyhow::Result<()> {
    let home = tempfile::tempdir()?;
    let path = home.path().join("statistics.sqlite");
    let db = rusqlite::Connection::open(&path)?;
    db.pragma_update(None, "user_version", 99)?;
    assert!(Store::open(&path).is_err());
    Ok(())
}

#[test]
fn ongoing_monitoring_recycles_the_write_ahead_log() -> anyhow::Result<()> {
    let home = tempfile::tempdir()?;
    let store = Store::open(&home.path().join("statistics.sqlite"))?;
    for second in 0..200 {
        store.traffic("train", "Lab", second, 0, 128, 0)?;
    }
    let wal = home.path().join("statistics.sqlite-wal");
    assert!(wal.metadata()?.len() < 256 * 1024);
    Ok(())
}

#[test]
fn simultaneous_servers_count_time_once_and_cards_independently() {
    let store = Store::memory().unwrap();
    let hour = 3600;
    let at = day_start("2026-12-23").unwrap();
    store
        .record(
            &host("alpha", "A5000", 2, &["lee"]),
            "Lab",
            at + 10 * hour,
            at + 16 * hour,
        )
        .unwrap();
    store
        .record(
            &host("beta", "4090", 4, &["lee"]),
            "Lab",
            at + 14 * hour,
            at + 18 * hour,
        )
        .unwrap();
    let report = store
        .report(&Query::default(), at + 19 * hour, &[])
        .unwrap();
    assert_eq!(report.totals.seconds, 8 * 3600);
    assert_eq!(report.totals.card_seconds, 28 * 3600);
    assert_eq!(report.totals.peak, 6);
    assert_eq!(report.servers[0].totals.seconds, 4 * 3600);
}

#[test]
fn shared_card_and_incomplete_inventory_are_not_double_counted_or_idle() {
    let store = Store::memory().unwrap();
    let at = day_start("2026-12-23").unwrap();
    let mut sample = host("alpha", "A5000", 1, &["lee", "lee", "sam"]);
    sample.gpus[0].power_w = Some(200.);
    sample.gpus[0].utilization = Some(0);
    store.record(&sample, "Lab", at, at + 3600).unwrap();
    let mut missing = host("alpha", "A5000", 1, &[]);
    missing.gpus[0].processes_complete = false;
    store
        .record(&missing, "New", at + 7200, at + 10800)
        .unwrap();
    let run = |view| {
        store
            .report(
                &Query {
                    view,
                    period: Period::Today,
                    ..Default::default()
                },
                at + 10800,
                &[],
            )
            .unwrap()
    };
    let fleet = run(View::Fleet);
    assert_eq!(fleet.totals.card_seconds, 3600);
    assert_eq!(fleet.totals.unknown_seconds, 3600);
    assert_eq!(fleet.totals.idle_seconds, 0);
    assert_eq!(fleet.totals.energy_kwh, 0.2);
    let people = run(View::Leaderboard);
    assert_eq!(people.users.len(), 2);
    for row in people.users {
        assert_eq!(row.totals.shared_seconds, 3600);
        assert_eq!(row.totals.power_w.seconds, 0);
    }
    let mine = run(View::Me);
    assert_eq!(mine.totals.card_seconds, 3600);
    assert_eq!(mine.totals.coverage, 1. / 3.);
    assert!(mine.servers[0].removed);
    let old = store
        .report(
            &Query {
                group: Some("Lab".into()),
                view: View::Fleet,
                ..Default::default()
            },
            at + 10800,
            &[],
        )
        .unwrap();
    assert_eq!(old.totals.unknown_seconds, 0);
}

#[test]
fn reset_excludes_pending_samples_and_unknown_legacy_bytes_from_daily_exports() {
    let mut db = Store::memory().unwrap();
    let at = day_start("2026-12-23").unwrap();
    let q = Query {
        view: View::Monitoring,
        period: Period::All,
        ..Default::default()
    };
    db.traffic("a,b", "lab", at, 30, 45, 1).unwrap();
    let report = db.report(&q, at + 10, &[]).unwrap();
    assert_eq!(report.totals.bytes(), 75);
    assert!(report.csv().contains("\"a,b\""));
    db.clear(at + 20).unwrap();
    db.record(&host("a,b", "A", 1, &["lee"]), "lab", at, at + 10)
        .unwrap();
    let report = db.report(&q, at + 30, &[]).unwrap();
    assert_eq!(report.lifetime_bytes, 0);
    assert!(report.days.is_empty());
}

#[test]
fn a_model_filter_preserves_a_fully_truncated_day() {
    let store = Store::memory().unwrap();
    let day = day_start("2026-12-23").unwrap();
    store
        .record(&host("train", "A100", 1, &["lee"]), "Lab", day - 10, day)
        .unwrap();
    store
        .truncated(
            "train",
            "Lab",
            Range {
                start: day,
                end: day + 3600,
            },
        )
        .unwrap();
    let report = |model: &str| {
        store
            .report(
                &Query {
                    period: Period::Today,
                    model: Some(model.into()),
                    ..Default::default()
                },
                day + 3600,
                &[],
            )
            .unwrap()
    };
    assert!(report("A100").totals.history_truncated);
    assert!(!report("H100").totals.history_truncated);
}

#[test]
fn truncation_follows_the_affected_days_and_scope_without_counting_idle_time() {
    let mut store = Store::memory().unwrap();
    let midnight = day_start("2026-12-23").unwrap();
    let gap = Range {
        start: midnight - 10,
        end: midnight + 20,
    };
    store.truncated("train", "Lab", gap).unwrap();
    let report = |q: Query| store.report(&q, midnight + 60, &[]).unwrap();
    let mut query = Query {
        view: View::Fleet,
        period: Period::All,
        ..Default::default()
    };
    let fleet = report(query.clone());
    assert_eq!(fleet.range.start, gap.start);
    assert!(fleet.days["2026-12-22"].history_truncated);
    assert!(fleet.days["2026-12-23"].history_truncated);
    assert_eq!(fleet.totals.idle_seconds, 0);
    assert!(fleet.csv().lines().nth(1).unwrap().ends_with(",true"));
    query.group = Some("Other".into());
    assert!(!report(query.clone()).totals.history_truncated);
    query.group = None;
    query.server = Some("eval".into());
    assert!(!report(query).totals.history_truncated);
    store.clear(midnight).unwrap();
    store.truncated("train", "Lab", gap).unwrap();
    let today = store.report(&Query::default(), midnight + 60, &[]).unwrap();
    assert!(!today.days.contains_key("2026-12-22"));
    assert!(today.days["2026-12-23"].history_truncated);
}

#[test]
fn one_day_of_paused_observations_preserves_peaks_and_gaps() {
    let store = Store::memory().unwrap();
    let start = day_start("2026-12-23").unwrap();
    let mut sample = host("train", "A100", 8, &["lee"]);
    for hour in 0..24 {
        let mut batch = Batch::default();
        for step in 0..360 {
            if step == 60 {
                continue;
            }
            let at = start + hour * 3600 + step * 10;
            sample.cpu_percent = Some(if step == 20 { 100 } else { 25 });
            batch.push(&Observation::new(&sample, &[]), "lab", at, at + 10);
        }
        store.write(&batch).unwrap();
    }
    let report = store
        .report(
            &Query {
                view: View::Fleet,
                period: Period::All,
                ..Default::default()
            },
            start + 86400,
            &[],
        )
        .unwrap();
    assert_eq!(report.hourly.len(), 24);
    assert_eq!(report.totals.cpu.peak, 100.);
    assert_eq!(report.totals.cpu.seconds, 86160);
    assert_eq!(report.totals.card_seconds, 689280);
}

#[test]
fn comparisons_do_not_include_later_traffic_or_a_whole_partial_hour() {
    let store = Store::memory().unwrap();
    let before = day_start("2026-12-22").unwrap();
    let now = day_start("2026-12-23").unwrap() + 1800;
    store
        .traffic("train", "Lab", before + 100, 4040, 100, 1)
        .unwrap();
    store
        .traffic("train", "Lab", before + 1900, 60, 200, 0)
        .unwrap();
    let mut h = host("train", "T4", 1, &[]);
    h.gpus[0].power_w = Some(100.);
    store.record(&h, "Lab", before, before + 3600).unwrap();
    let previous = |view| {
        store
            .report(
                &Query {
                    view,
                    period: Period::Today,
                    ..Default::default()
                },
                now,
                &[],
            )
            .unwrap()
            .previous
            .unwrap()
    };
    let traffic = previous(View::Monitoring);
    assert_eq!(
        (traffic.upload, traffic.download, traffic.interruptions),
        (4040, 100, 1)
    );
    let fleet = previous(View::Fleet);
    assert_eq!(fleet.power_w.seconds, 1800);
    assert_eq!(fleet.energy_kwh, 0.05);
}

#[test]
fn daily_coverage_counts_only_hosts_with_the_selected_model() {
    let store = Store::memory().unwrap();
    let at = day_start("2026-12-23").unwrap();
    for (alias, model) in [("train", "H100"), ("other", "A100")] {
        store
            .record(&host(alias, model, 1, &["lee"]), "Lab", at - 10, at + 10)
            .unwrap();
        store.traffic(alias, "Lab", at, 30, 10, 0).unwrap();
    }
    let q = Query {
        model: Some("H100".into()),
        period: Period::All,
        ..Default::default()
    };
    let r = store.report(&q, at + 20, &[]).unwrap();
    assert_eq!(r.totals.coverage, 2. / 3.);
    assert_eq!(r.days["2026-12-22"].coverage, 1.);
    assert_eq!(r.days["2026-12-23"].coverage, 0.5);
    assert_eq!(r.servers[0].days["2026-12-23"].coverage, 0.5);
    assert_eq!(r.days["2026-12-23"].active_days, 1);
    assert_eq!(r.models[0].days["2026-12-22"].active_days, 1);
}

#[test]
fn filtering_a_login_preserves_both_leaderboard_positions() {
    let store = Store::memory().unwrap();
    let at = day_start("2026-12-23").unwrap();
    let yesterday = day_start("2026-12-22").unwrap();
    for (login, count) in [("ada", 3), ("lee", 2), ("sam", 1)] {
        store
            .record(
                &host(login, "A100", count, &[login]),
                "Lab",
                yesterday,
                yesterday + 10,
            )
            .unwrap();
        store
            .record(
                &host(login, "A100", 4 - count, &[login]),
                "Lab",
                at,
                at + 10,
            )
            .unwrap();
    }
    let q = Query {
        view: View::Leaderboard,
        user: Some("ada".into()),
        period: Period::Today,
        ..Default::default()
    };
    let r = store.report(&q, at + 20, &[]).unwrap();
    assert_eq!(r.users.len(), 1);
    let row = serde_json::to_value(&r.users[0]).unwrap();
    assert_eq!(row["rank"], 3);
    assert_eq!(row["previous_rank"], 1);
    assert_eq!(r.totals.card_seconds, 10);
}

#[test]
fn one_incomplete_card_does_not_hide_another_models_observations() {
    let store = Store::memory().unwrap();
    let mut sample = host("train", "A100", 2, &["lee"]);
    sample.gpus[1].model = "T4".into();
    sample.gpus[1].processes_complete = false;
    store.record(&sample, "Lab", 10, 20).unwrap();
    let q = Query {
        period: Period::All,
        ..Default::default()
    };
    let r = store.report(&q, 20, &[]).unwrap();
    assert_eq!(r.totals.coverage, 0.);
    assert_eq!(
        r.models
            .iter()
            .find(|m| m.name == "A100")
            .unwrap()
            .totals
            .coverage,
        1.
    );
    assert_eq!(
        r.models
            .iter()
            .find(|m| m.name == "T4")
            .unwrap()
            .totals
            .coverage,
        0.
    );
}
