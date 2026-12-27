use jiff::{Span, Timestamp, ToSpan, civil::Date, tz::TimeZone};
use serde::Serialize;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Period {
    Today,
    Yesterday,
    Week,
    LastWeek,
    #[default]
    Month,
    LastMonth,
    Year,
    LastYear,
    All,
    Custom {
        from: String,
        to: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Range {
    pub start: i64,
    pub end: i64,
}

#[derive(Debug)]
pub struct Windows {
    pub current: Range,
    pub previous: Option<Range>,
    pub year_ago: Option<Range>,
}

const MAX_DAYS: i32 = 36_600;

pub fn windows(period: &Period, offset: i32, now: i64, earliest: i64) -> Result<Windows, String> {
    let zone = TimeZone::system();
    let now = Timestamp::from_second(now).map_err(|e| e.to_string())?;
    let today = zone.to_datetime(now).date();
    let last = matches!(
        period,
        Period::Yesterday | Period::LastWeek | Period::LastMonth | Period::LastYear
    );
    let offset = i64::from(offset) - i64::from(last);
    let (base, step) = match period {
        Period::Today | Period::Yesterday => (today, 1.day()),
        Period::Week | Period::LastWeek => (
            today.saturating_sub(today.weekday().to_monday_zero_offset().days()),
            1.week(),
        ),
        Period::Month | Period::LastMonth => (today.first_of_month(), 1.month()),
        Period::Year | Period::LastYear => (today.first_of_year(), 1.year()),
        Period::Custom { from, to } => {
            let from = parse(from)?;
            let days = from
                .until(parse(to)?)
                .map_err(|e| e.to_string())?
                .get_days()
                + 1;
            if !(1..=MAX_DAYS).contains(&days) {
                return Err(format!("Select between 1 and {MAX_DAYS} days"));
            }
            (from, days.days())
        }
        Period::All => {
            let end = now.as_second();
            if offset != 0
                || earliest > end
                || end.saturating_sub(earliest) > i64::from(MAX_DAYS) * 86400
            {
                return Err("Invalid history range".into());
            }
            return Ok(Windows {
                current: Range {
                    start: earliest,
                    end,
                },
                previous: None,
                year_ago: None,
            });
        }
    };
    let shift = step.checked_mul(offset).map_err(|e| e.to_string())?;
    let start = base.checked_add(shift).map_err(|e| e.to_string())?;
    if start > today {
        return Err("Period starts in the future".into());
    }
    calendar(&zone, now, start, step).map_err(|e| e.to_string())
}

fn calendar(
    zone: &TimeZone,
    now: Timestamp,
    start: Date,
    step: Span,
) -> Result<Windows, jiff::Error> {
    let end = midnight(zone, start.checked_add(step)?)?;
    let current = Range {
        start: midnight(zone, start)?,
        end: end.min(now.as_second()),
    };
    let local = zone.to_datetime(now);
    let progress = if step.get_years() != 0 {
        start.until((jiff::Unit::Month, local.date()))?
    } else {
        start.until(local.date())?
    };
    // A comparison week must also start on Monday.
    let year = if step.get_weeks() != 0 {
        52.weeks()
    } else {
        1.year()
    };
    let comparison = |day: Date| -> Result<Range, jiff::Error> {
        let mut finish = midnight(zone, day.checked_add(step)?)?;
        if current.end < end {
            let cutoff = day.checked_add(progress)?.to_datetime(local.time());
            finish = finish.min(zone.to_timestamp(cutoff)?.as_second());
        }
        Ok(Range {
            start: midnight(zone, day)?,
            end: finish,
        })
    };
    Ok(Windows {
        current,
        previous: Some(comparison(start.checked_sub(step)?)?),
        year_ago: Some(comparison(start.checked_sub(year)?)?),
    })
}

fn parse(iso: &str) -> Result<Date, String> {
    if iso.len() == 10
        && let Ok(day) = iso.parse::<Date>()
        && day.to_string() == iso
    {
        return Ok(day);
    }
    Err("Expected a date in YYYY-MM-DD format".into())
}

fn midnight(zone: &TimeZone, day: Date) -> Result<i64, jiff::Error> {
    Ok(zone.to_timestamp(day.at(0, 0, 0, 0))?.as_second())
}

pub fn day_start(iso: &str) -> Result<i64, String> {
    midnight(&TimeZone::system(), parse(iso)?).map_err(|e| e.to_string())
}

pub(super) fn day_seconds(iso: &str, range: Range) -> Result<u64, String> {
    day_seconds_in(&TimeZone::system(), parse(iso)?, range).map_err(|e| e.to_string())
}

fn day_seconds_in(zone: &TimeZone, day: Date, range: Range) -> Result<u64, jiff::Error> {
    let start = midnight(zone, day)?;
    let end = midnight(zone, day.tomorrow()?)?;
    Ok((end.min(range.end) - start.max(range.start)).max(0) as u64)
}

pub fn date(seconds: i64) -> String {
    Timestamp::from_second(seconds)
        .map(|ts| TimeZone::system().to_datetime(ts).date().to_string())
        .unwrap_or_default()
}

pub fn hour(seconds: i64) -> (u8, u8, i64) {
    let Ok(ts) = Timestamp::from_second(seconds) else {
        return (0, 0, i64::MAX);
    };
    hour_in(&TimeZone::system(), ts)
}

fn hour_in(zone: &TimeZone, ts: Timestamp) -> (u8, u8, i64) {
    let seconds = ts.as_second();
    let local = zone.to_datetime(ts);
    let mut next = seconds + 3600 - i64::from(local.minute()) * 60 - i64::from(local.second());
    // A clock change can split an hour, even in zones with half-hour shifts.
    if let Some(change) = zone.following(ts).next() {
        next = next.min(change.timestamp().as_second());
    }
    (
        local.weekday().to_monday_zero_offset() as u8,
        local.hour() as u8,
        next,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start(iso: &str) -> i64 {
        day_start(iso).unwrap()
    }

    #[test]
    fn hour_bins_roll_from_sunday_to_monday() {
        let monday = start("2026-03-02");
        assert_eq!(hour(monday - 1), (6, 23, monday));
        assert_eq!(hour(monday + 25), (0, 0, monday + 3600));
    }

    #[test]
    fn lord_howe_repeats_only_the_last_half_of_hour_one() {
        let zone = TimeZone::get("Australia/Lord_Howe").unwrap();
        let shift: Timestamp = "2024-04-06T15:00:00Z".parse().unwrap();
        let at = shift.as_second();
        assert_eq!(hour_in(&zone, shift - 1.second()), (6, 1, at));
        assert_eq!(hour_in(&zone, shift), (6, 1, at + 1800));
    }

    #[test]
    fn new_york_days_span_23_or_25_hours_at_dst_changes() {
        let zone = TimeZone::get("America/New_York").unwrap();
        let range = Range {
            start: 0,
            end: i64::MAX,
        };
        for (iso, hours) in [("2024-03-10", 23), ("2024-11-03", 25)] {
            let seconds = day_seconds_in(&zone, parse(iso).unwrap(), range).unwrap();
            assert_eq!(seconds, hours * 3600);
        }
    }

    #[test]
    fn all_covers_observed_history_without_comparisons() {
        let now = start("2026-03-01");
        let first = now - 150;
        let w = windows(&Period::All, 0, now, first).unwrap();
        assert_eq!(
            w.current,
            Range {
                start: first,
                end: now
            }
        );
        assert!(w.previous.is_none() && w.year_ago.is_none());
        assert!(windows(&Period::All, 0, now, i64::MIN).is_err());
    }

    #[test]
    fn custom_dates_include_both_days_and_move_by_calendar_length() {
        let now = start("2026-04-01");
        let custom = |from: &str, to: &str| Period::Custom {
            from: from.into(),
            to: to.into(),
        };
        let pair = custom("2026-03-07", "2026-03-08");
        let w = windows(&pair, 0, now, 0).unwrap();
        assert_eq!(w.current.end, start("2026-03-09"));
        assert_eq!(
            w.previous.unwrap(),
            windows(&pair, -1, now, 0).unwrap().current
        );
        assert_eq!(
            windows(&pair, 1, now, 0).unwrap().current.start,
            w.current.end
        );
        for invalid in [
            custom("2026-02-02", "2026-02-01"),
            custom("0001-01-01", "2025-01-01"),
        ] {
            assert!(windows(&invalid, 0, now, 0).is_err());
        }
        assert!(windows(&pair, i32::MAX, now, 0).is_err());
    }

    #[test]
    fn navigation_preserves_mondays_and_complete_calendar_periods() {
        let now = start("2024-03-17");
        let last = windows(&Period::Week, -1, now, 0).unwrap();
        assert_eq!(
            last.current,
            Range {
                start: start("2024-03-04"),
                end: start("2024-03-11")
            }
        );
        assert_eq!(last.year_ago.unwrap().start, start("2023-03-06"));
        assert_eq!(
            windows(&Period::LastWeek, 1, now, 0).unwrap().current.start,
            last.current.end
        );
        let feb = windows(&Period::LastMonth, 0, now, 0).unwrap();
        assert_eq!(feb.previous.unwrap().end, start("2024-02-01"));
        assert_eq!(
            windows(&Period::Year, 0, now, 0)
                .unwrap()
                .previous
                .unwrap()
                .end,
            start("2023-03-17")
        );
        assert_eq!(
            windows(&Period::Yesterday, 0, now, 0).unwrap().current.end,
            now
        );
        assert!(windows(&Period::Year, i32::MIN, now, 0).is_err());
        assert!(windows(&Period::Today, 1, now, 0).is_err());
    }

    #[test]
    fn month_compares_local_progress_and_caps_short_february() {
        let now = start("2024-03-15") + 43200;
        let w = windows(&Period::default(), 0, now, 0).unwrap();
        assert_eq!(
            w.current,
            Range {
                start: start("2024-03-01"),
                end: now
            }
        );
        assert_eq!(w.previous.unwrap().end, start("2024-02-15") + 43200);
        assert_eq!(w.year_ago.unwrap().end, start("2023-03-15") + 43200);
        let late = windows(&Period::Month, 0, start("2024-03-31"), 0).unwrap();
        assert_eq!(late.previous.unwrap().end, start("2024-03-01"));
    }

    #[test]
    fn local_dates_require_iso_calendar_days() {
        assert_eq!(date(start("2024-02-29")), "2024-02-29");
        for bad in ["2025-02-29", "2024-02-29T00:00", "20240229"] {
            assert!(day_start(bad).is_err());
        }
    }
}
