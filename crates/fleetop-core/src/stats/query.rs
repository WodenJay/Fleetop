use super::{
    store::{Card, Metrics, State},
    *,
};
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet};

type Map = BTreeMap<String, Bucket>;
#[derive(Default)]
struct Bucket {
    totals: Totals,
    events: BTreeMap<i64, i32>,
    days: Map,
    devices: Map,
    models: BTreeSet<String>,
    me: bool,
}

impl Bucket {
    fn count(&mut self, period: Range, day: &str, shared: bool, exclusive: bool) {
        self.interval(period, shared, exclusive);
        self.days
            .entry(day.into())
            .or_default()
            .interval(period, shared, exclusive);
    }
    fn interval(&mut self, period: Range, shared: bool, exclusive: bool) {
        *self.events.entry(period.start).or_default() += 1;
        *self.events.entry(period.end).or_default() -= 1;
        let seconds = (period.end - period.start) as u64;
        self.totals.card_seconds += seconds;
        if shared {
            self.totals.shared_seconds += seconds
        }
        if exclusive {
            self.totals.exclusive_seconds += seconds
        }
    }
    fn finish(&mut self) {
        let mut n = 0i32;
        let mut last = 0;
        for (&at, delta) in &self.events {
            if n > 0 {
                self.totals.seconds += (at - last) as u64
            }
            n += delta;
            self.totals.peak = self.totals.peak.max(n as u32);
            last = at;
        }
        for day in self.days.values_mut() {
            day.finish();
        }
        self.totals.active_days = self.days.values().filter(|d| d.totals.seconds > 0).count();
    }
    fn row(mut self, name: String) -> Row {
        self.finish();
        Row {
            name,
            model: self.models.into_iter().collect::<Vec<_>>().join(", "),
            totals: self.totals,
            days: self.days.into_iter().map(|(d, b)| (d, b.totals)).collect(),
            devices: rows(self.devices),
            me: self.me,
            ..Default::default()
        }
    }
}

fn rows(map: Map) -> Vec<Row> {
    let mut rows: Vec<_> = map.into_iter().map(|(k, b)| b.row(k)).collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.totals.card_seconds));
    rows
}

impl Bucket {
    fn update(&mut self, day: &str, mut f: impl FnMut(&mut Totals)) {
        f(&mut self.totals);
        f(&mut self.days.entry(day.into()).or_default().totals);
    }
    fn fleet(&mut self, day: &str, card: &Card, metrics: &[Metric; 4], seconds: u64) {
        self.update(day, |t| {
            if !card.busy {
                if card.complete {
                    t.idle_seconds += seconds
                } else {
                    t.unknown_seconds += seconds
                }
            }
            let [util, mem, temp, power] = metrics;
            t.utilization.add(util);
            if card.busy {
                t.efficiency.add(util)
            }
            t.memory_mib.add(mem);
            t.temperature_c.add(temp);
            t.power_w.add(power);
            t.energy_kwh += power.mean * power.seconds as f64 / 3_600_000.;
        });
    }
    fn cover(&mut self, seconds: u64) {
        self.totals.coverage = if seconds == 0 {
            0.
        } else {
            (self.totals.observed_seconds as f64 / seconds as f64).min(1.)
        };
    }
}

#[derive(Default)]
struct Summary {
    overall: Bucket,
    servers: Map,
    models: Map,
    users: Map,
    available: BTreeMap<usize, (u64, u64)>,
    hours: BTreeMap<(String, i64), Metric>,
}

impl Summary {
    fn run(&mut self, q: &Query, alias: &str, period: Range, state: State, metrics: Metrics) {
        let day = date(period.start);
        let seconds = (period.end - period.start) as u64;
        let server = self.servers.entry(alias.into()).or_default();
        let fleet = q.view == View::Fleet;
        let monitoring = q.view == View::Monitoring;
        let mut free = 0;
        let mut complete = !state.incomplete;
        let mut count = 0;
        if !monitoring {
            for (card, sensors) in state.cards.iter().zip(&metrics.cards) {
                if q.model.as_ref().is_some_and(|model| model != &card.model) {
                    continue;
                }
                count += 1;
                let shared = card.users.len() > 1;
                let exclusive = card.complete && card.users.len() == 1;
                complete &= card.complete && (!card.busy || !card.users.is_empty() || fleet);
                free += u32::from(!card.busy && card.complete);
                if q.view == View::Leaderboard {
                    for user in &card.users {
                        if q.user.as_ref().is_some_and(|u| u != user) {
                            continue;
                        }
                        let person = self.users.entry(user.clone()).or_default();
                        person.me |= *user == state.login;
                        person.models.insert(card.model.clone());
                        person.count(period, &day, shared, exclusive);
                    }
                }
                let included = match q.view {
                    View::Me => card.users.contains(q.user.as_ref().unwrap_or(&state.login)),
                    _ => q.user.as_ref().is_none_or(|user| card.users.contains(user)),
                };
                if !included {
                    continue;
                }
                server.models.insert(card.model.clone());
                let model = self.models.entry(card.model.clone()).or_default();
                let device = server.devices.entry(card.id.clone()).or_default();
                device.models.insert(card.model.clone());
                if fleet && q.user.is_none() {
                    device.fleet(&day, card, sensors, seconds);
                    model.fleet(&day, card, sensors, seconds);
                    self.overall.fleet(&day, card, sensors, seconds);
                }
                if card.busy {
                    device.count(period, &day, shared, exclusive);
                    model.count(period, &day, shared, exclusive);
                    self.overall.count(period, &day, shared, exclusive);
                    server.count(period, &day, shared, exclusive);
                }
                if fleet && q.user.is_none() {
                    server.fleet(&day, card, sensors, seconds);
                }
            }
        }
        if !monitoring && q.model.is_some() && count == 0 {
            return;
        }
        for b in [&mut self.overall, server] {
            b.update(&day, |t| {
                if monitoring || (complete && (count > 0 || fleet)) {
                    t.observed_seconds += seconds
                }
                if fleet && q.user.is_none() {
                    t.cpu.add(&metrics.cpu)
                }
            });
        }
        if fleet && q.user.is_none() {
            let (weekday, hour, next) = period::hour(period.start);
            let threshold = q.free_cards.max(1);
            if count > 0 && (complete || free >= threshold) {
                let bin = self
                    .available
                    .entry(usize::from(weekday) * 24 + usize::from(hour))
                    .or_default();
                bin.1 += seconds;
                if free >= threshold {
                    bin.0 += seconds;
                }
            }
            if metrics.cpu.seconds > 0 {
                self.hours
                    .entry((alias.into(), next - 3600))
                    .or_default()
                    .add(&metrics.cpu);
            }
        }
    }

    fn coverage(&mut self, range: Range) {
        let elapsed = (range.end - range.start).max(0) as u64;
        for b in self.servers.values_mut() {
            b.cover(elapsed)
        }
        self.overall.cover(elapsed * self.servers.len() as u64);
        for b in self.users.values_mut() {
            b.totals.coverage = self.overall.totals.coverage
        }
    }
}

impl Store {
    fn summarize(&self, q: &Query, range: Range, current: bool) -> Result<Summary> {
        let mut summary = Summary::default();
        let selected = |alias: &str, group: &str| {
            q.server.as_deref().is_none_or(|a| a == alias)
                && q.group.as_deref().is_none_or(|g| g == group)
        };
        self.runs(range, |alias, group, period, state, metrics| {
            if selected(alias, group) {
                summary.run(q, alias, period, state, metrics);
            }
        })?;
        // The live bucket can already contain transfers in this wall-clock second.
        let transfer_range = Range {
            start: range.start,
            end: range.end + i64::from(current),
        };
        self.transfers(transfer_range, |alias, group, day, count| {
            if !selected(alias, group) {
                return;
            }
            let server = summary.servers.entry(alias.into()).or_default();
            if q.view == View::Monitoring {
                for b in [&mut summary.overall, server] {
                    b.update(day, |t| {
                        t.upload += count.upload;
                        t.download += count.download;
                        t.interruptions += count.interruptions;
                    });
                }
            }
        })?;
        summary.coverage(range);
        if q.view == View::Me || q.model.is_some() {
            summary.servers.retain(|_, b| !b.devices.is_empty());
        }
        Ok(summary)
    }

    pub(crate) fn report(&self, q: &Query, now: i64, aliases: &[String]) -> Result<Report> {
        let since: Option<i64> = self.db.query_row(
            "SELECT min(at_time) FROM (SELECT min(start) AS at_time FROM runs
        UNION ALL SELECT min(first) FROM traffic)",
            [],
            |r| r.get(0),
        )?;
        let windows = period::windows(&q.period, q.offset, now, since.unwrap_or(now))
            .map_err(anyhow::Error::msg)?;
        let current = self.summarize(q, windows.current, windows.current.end == now)?;
        let overall = current.overall.row(String::new());
        let mut servers = rows(current.servers);
        for server in &mut servers {
            server.removed = !aliases.contains(&server.name)
        }
        if q.view == View::Monitoring {
            servers.sort_by_key(|r| std::cmp::Reverse(r.totals.bytes()));
        }
        let mut users = rows(current.users);
        let previous = windows
            .previous
            .map(|range| self.summarize(q, range, false))
            .transpose()?
            .map(|prior| {
                let ranks: BTreeMap<_, _> = rows(prior.users)
                    .into_iter()
                    .enumerate()
                    .map(|(i, r)| (r.name, i + 1))
                    .collect();
                for r in &mut users {
                    r.previous_rank = ranks.get(&r.name).copied()
                }
                prior.overall.row(String::new()).totals
            });
        let year_ago = windows
            .year_ago
            .map(|range| self.summarize(q, range, false))
            .transpose()?
            .map(|s| s.overall.row(String::new()).totals);
        let Summary {
            models,
            available,
            hours,
            ..
        } = current;
        let availability = (0..168)
            .map(|i| {
                available
                    .get(&i)
                    .map(|&(yes, total)| yes as f64 / total as f64)
            })
            .collect();
        let hourly = hours
            .into_iter()
            .map(|((server, start), cpu)| Hour { server, start, cpu })
            .collect();
        let (legacy, bytes): (i64, i64) = self.db.query_row(
            "SELECT legacy,(SELECT coalesce(sum(up+down),0) FROM traffic) FROM metadata",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let mut options = Options::default();
        let mut stmt = self
            .db
            .prepare("SELECT alias,team FROM traffic UNION SELECT alias,team FROM runs")?;
        let mut choices = stmt.query([])?;
        while let Some(row) = choices.next()? {
            options.servers.push(row.get(0)?);
            options.groups.push(row.get(1)?);
        }
        let mut stmt = self.db.prepare("SELECT state FROM states")?;
        let mut states = stmt.query([])?;
        while let Some(row) = states.next()? {
            let state: State = serde_json::from_str(row.get_ref(0)?.as_str()?)?;
            options.max_devices = options.max_devices.max(state.cards.len());
            for card in state.cards {
                options.models.push(card.model);
                options.users.extend(card.users);
            }
        }
        for items in [
            &mut options.servers,
            &mut options.groups,
            &mut options.users,
            &mut options.models,
        ] {
            items.sort();
            items.dedup();
        }
        let size = ["", "-wal", "-shm"]
            .iter()
            .filter_map(|tail| {
                let mut p = self.path.as_os_str().to_owned();
                p.push(tail);
                std::fs::metadata(p).ok().map(|m| m.len())
            })
            .sum();
        Ok(Report {
            view: q.view,
            range: windows.current,
            totals: overall.totals,
            days: overall.days,
            servers,
            models: rows(models),
            users,
            previous,
            year_ago,
            availability,
            hourly,
            options,
            path: self.path.clone(),
            size,
            since: since.map(date),
            lifetime_bytes: legacy as u64 + bytes as u64,
            legacy_bytes: legacy as u64,
        })
    }
}
