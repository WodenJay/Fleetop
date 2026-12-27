use super::{Metric, Range, codec::Codec, period};
use crate::model::{IgnoreRule, Occupancy, Snapshot};
use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

pub(crate) struct Store {
    pub(super) db: Connection,
    pub(super) codec: Codec,
    pub(super) path: PathBuf,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub(super) struct State {
    pub login: String,
    pub incomplete: bool,
    pub cards: Vec<Card>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub(super) struct Card {
    pub id: String,
    pub model: String,
    pub users: Vec<String>,
    pub complete: bool,
    pub busy: bool,
}

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Metrics {
    pub cpu: Metric,
    pub cards: Vec<[Metric; 4]>,
}

impl Metric {
    pub(super) fn add(&mut self, other: &Self) {
        if other.seconds == 0 {
            return;
        }
        self.mean +=
            (other.mean - self.mean) * other.seconds as f64 / (self.seconds + other.seconds) as f64;
        self.peak = if self.seconds == 0 {
            other.peak
        } else {
            self.peak.max(other.peak)
        };
        self.seconds += other.seconds;
    }
    fn sample(&mut self, value: Option<f64>, seconds: u64) {
        if let Some(x) = value.filter(|x| x.is_finite()) {
            self.add(&Self {
                mean: x,
                peak: x,
                seconds,
            })
        }
    }
}

// Retain only what the next interval needs, never the process list or commands.
pub(crate) struct Observation {
    alias: String,
    state: State,
    cpu_percent: Option<u8>,
    sensors: Vec<[Option<f64>; 4]>,
}

impl Observation {
    pub fn new(sample: &Snapshot, rules: &[IgnoreRule]) -> Self {
        let mut filtered;
        let host = if rules.is_empty() {
            sample
        } else {
            filtered = Snapshot {
                gpus: sample.gpus.clone(),
                processes: sample.processes.clone(),
                ..Default::default()
            };
            filtered.apply_rules(rules);
            &filtered
        };
        let cards = host
            .gpus
            .iter()
            .map(|g| {
                let mut users: Vec<_> = g.allocations.iter().map(|a| a.user.clone()).collect();
                users.sort();
                users.dedup();
                // A complete process list can still contain an unidentified job.
                let anonymous = host.processes.iter().flatten().any(|job| {
                    job.user.is_none() && job.devices.iter().any(|device| device.id == g.id)
                });
                Card {
                    id: g.id.vendor.device_label(&g.id.physical),
                    model: g.model.clone(),
                    users,
                    complete: g.processes_complete && !anonymous,
                    busy: g.occupancy() == Occupancy::Taken,
                }
            })
            .collect();
        Self {
            alias: sample.alias.clone(),
            state: State {
                login: sample.ssh_user.clone(),
                incomplete: sample.inventory_failed(),
                cards,
            },
            cpu_percent: sample.cpu_percent,
            sensors: sample
                .gpus
                .iter()
                .map(|g| {
                    [
                        g.utilization.map(f64::from),
                        g.memory.used_mib.map(|n| n as f64),
                        g.temperature_c.map(f64::from),
                        g.power_w.map(f64::from),
                    ]
                })
                .collect(),
        }
    }
}

impl Metrics {
    fn observe(&mut self, host: &Observation, seconds: u64) {
        self.cpu.sample(host.cpu_percent.map(f64::from), seconds);
        self.cards.resize_with(host.sensors.len(), Default::default);
        for (metrics, values) in self.cards.iter_mut().zip(&host.sensors) {
            for (metric, &value) in metrics.iter_mut().zip(values) {
                metric.sample(value, seconds);
            }
        }
    }
}

struct Run {
    alias: String,
    group: String,
    start: i64,
    end: i64,
    boundary: i64,
    state: State,
    metrics: Metrics,
}

// Fold an archive chunk before taking the database write lock. Stable
// ownership costs one update per hour, not one per ten-second sample.
#[derive(Default)]
pub(crate) struct Batch {
    runs: Vec<Run>,
    cutoff: i64,
}

impl Batch {
    pub fn push(&mut self, host: &Observation, group: &str, mut start: i64, end: i64) {
        if start < self.cutoff || start >= end {
            return;
        }
        while start < end {
            if !self.runs.last().is_some_and(|r| {
                r.alias == host.alias
                    && r.group == group
                    && r.end == start
                    && r.boundary > start
                    && r.state == host.state
            }) {
                self.runs.push(Run {
                    alias: host.alias.clone(),
                    group: group.into(),
                    start,
                    end: start,
                    boundary: period::hour(start).2,
                    state: host.state.clone(),
                    metrics: Metrics::default(),
                });
            }
            let r = self.runs.last_mut().unwrap();
            r.end = end.min(r.boundary);
            r.metrics.observe(host, (r.end - start) as u64);
            start = r.end;
        }
    }
}

impl Metrics {
    fn merge(&mut self, other: &Self) {
        self.cpu.add(&other.cpu);
        for (a, b) in self.cards.iter_mut().zip(&other.cards) {
            for (x, y) in a.iter_mut().zip(b) {
                x.add(y)
            }
        }
    }
}

impl Store {
    #[cfg(test)]
    pub(super) fn memory() -> Result<Self> {
        Self::open(Path::new(":memory:"))
    }
    pub(crate) fn open(path: &Path) -> Result<Self> {
        let db = Connection::open(path)?;
        db.busy_timeout(Duration::from_secs(2))?;
        let (version, empty): (i64, bool) = db.query_row(
            "SELECT user_version, NOT EXISTS(SELECT 1 FROM sqlite_schema) FROM pragma_user_version",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        match version {
            1 => (),
            0 if empty => db.pragma_update(None, "user_version", 1)?,
            _ => anyhow::bail!("Unsupported statistics format {version}"),
        }
        // The default 1000-page WAL can dwarf the compressed history.
        // Allow 32 typical 4 KiB pages plus room for headers and a small commit.
        db.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             PRAGMA wal_autocheckpoint=32;
             PRAGMA journal_size_limit=147456;
             CREATE TABLE IF NOT EXISTS states(id INTEGER PRIMARY KEY, state BLOB UNIQUE);
             CREATE TABLE IF NOT EXISTS runs(
                alias TEXT, team TEXT, start INTEGER, stop INTEGER, state_id INTEGER, metrics BLOB,
                PRIMARY KEY(alias,start)
             ) WITHOUT ROWID;
             CREATE INDEX IF NOT EXISTS by_time ON runs(stop);
             CREATE INDEX IF NOT EXISTS by_team ON runs(alias,team);
             CREATE TABLE IF NOT EXISTS truncations(
                alias TEXT, team TEXT, start INTEGER, stop INTEGER,
                PRIMARY KEY(alias,start)
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS traffic(
                alias TEXT, team TEXT, day TEXT, bucket INTEGER, first INTEGER, up INTEGER, down INTEGER, breaks INTEGER, events BLOB,
                PRIMARY KEY(alias,team,day,bucket)
             ) WITHOUT ROWID;
             CREATE INDEX IF NOT EXISTS traffic_time ON traffic(bucket);
             CREATE TABLE IF NOT EXISTS metadata(id INTEGER PRIMARY KEY,cutoff INTEGER,legacy INTEGER);"
        )?;
        let old = path.with_file_name("usage.bytes");
        if !db.prepare("SELECT 1 FROM metadata")?.exists([])? {
            let legacy =
                if path != Path::new(":memory:") && old.exists() && old.metadata()?.len() > 0 {
                    u64::from_le_bytes(
                        std::fs::read(&old)?
                            .try_into()
                            .map_err(|_| anyhow::anyhow!("Invalid usage total"))?,
                    )
                } else {
                    0
                };
            db.execute(
                "INSERT OR IGNORE INTO metadata VALUES(1,0,?)",
                [i64::try_from(legacy)?],
            )?;
        }
        Ok(Self {
            db,
            codec: Codec::new()?,
            path: path.into(),
        })
    }

    pub(crate) fn batch(&self) -> Result<Batch> {
        let cutoff = self
            .db
            .query_row("SELECT cutoff FROM metadata", [], |r| r.get(0))?;
        Ok(Batch {
            cutoff,
            ..Default::default()
        })
    }

    #[cfg(test)]
    pub(super) fn record(&self, host: &Snapshot, group: &str, start: i64, end: i64) -> Result<()> {
        let mut batch = self.batch()?;
        batch.push(&Observation::new(host, &[]), group, start, end);
        self.write(&batch)
    }

    pub(crate) fn write(&self, batch: &Batch) -> Result<()> {
        if batch.runs.is_empty() {
            return Ok(());
        }
        let tx = rusqlite::Transaction::new_unchecked(
            &self.db,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let cutoff: i64 = tx.query_row("SELECT cutoff FROM metadata", [], |r| r.get(0))?;
        for run in &batch.runs {
            if run.start < cutoff {
                continue;
            }
            let state = self.codec.encode(&run.state)?;
            tx.execute("INSERT OR IGNORE INTO states(state) VALUES(?)", [&state])?;
            let id: i64 = tx.query_row("SELECT id FROM states WHERE state=?", [&state], |r| {
                r.get(0)
            })?;
            let previous = tx
                .query_row(
                    "SELECT start,stop,team,state_id,metrics FROM runs
                 WHERE alias=? ORDER BY start DESC LIMIT 1",
                    [&run.alias],
                    |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, i64>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, i64>(3)?,
                            r.get::<_, Vec<u8>>(4)?,
                        ))
                    },
                )
                .optional()?;
            let mut start = run.start;
            let mut merged = None;
            if let Some((begin, until, team, prior, data)) = previous {
                if until > start {
                    continue;
                }
                if until == start
                    && team == run.group
                    && prior == id
                    && period::hour(begin).2 == run.boundary
                {
                    start = begin;
                    let mut metrics: Metrics = self.codec.decode(&data)?;
                    metrics.merge(&run.metrics);
                    merged = Some(metrics);
                }
            }
            let metrics = self.codec.encode(merged.as_ref().unwrap_or(&run.metrics))?;
            tx.execute(
                "INSERT OR REPLACE INTO runs VALUES(?,?,?,?,?,?)",
                params![run.alias, run.group, start, run.end, id, metrics],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub(super) fn runs(
        &self,
        range: Range,
        mut visit: impl FnMut(&str, &str, Range, State, Metrics),
    ) -> Result<()> {
        let mut stmt = self.db.prepare(
            "SELECT alias,team,start,stop,state,metrics FROM runs JOIN states ON state_id=states.id
             WHERE stop>? AND stop<=? AND start<? ORDER BY stop",
        )?;
        let mut rows = stmt.query([range.start, range.end + 3600, range.end])?;
        while let Some(r) = rows.next()? {
            let state: State = self.codec.decode(r.get_ref(4)?.as_blob()?)?;
            let mut metrics: Metrics = self.codec.decode(r.get_ref(5)?.as_blob()?)?;
            let (start, stop) = (r.get::<_, i64>(2)?, r.get::<_, i64>(3)?);
            let span = stop.min(range.end) - start.max(range.start);
            if span < stop - start {
                // Continuous measurements are hourly means, not point samples.
                for m in std::iter::once(&mut metrics.cpu).chain(metrics.cards.iter_mut().flatten())
                {
                    m.seconds =
                        (m.seconds as f64 * span as f64 / (stop - start) as f64).round() as u64;
                }
            }
            visit(
                r.get_ref(0)?.as_str()?,
                r.get_ref(1)?.as_str()?,
                Range {
                    start: r.get::<_, i64>(2)?.max(range.start),
                    end: r.get::<_, i64>(3)?.min(range.end),
                },
                state,
                metrics,
            );
        }
        Ok(())
    }

    pub(super) fn had_model(&self, alias: &str, at: i64, model: &str) -> Result<bool> {
        let prior: Option<Vec<u8>> = self
            .db
            .query_row(
                "SELECT state FROM runs JOIN states ON state_id=states.id
                 WHERE alias=? AND start<=? ORDER BY start DESC LIMIT 1",
                params![alias, at],
                |row| row.get(0),
            )
            .optional()?;
        let Some(prior) = prior else { return Ok(false) };
        Ok(self
            .codec
            .decode::<State>(&prior)?
            .cards
            .iter()
            .any(|c| c.model == model))
    }

    pub(crate) fn truncated(&self, alias: &str, group: &str, gap: Range) -> Result<()> {
        self.db.execute(
            "INSERT OR IGNORE INTO truncations
             SELECT ?1,?2,max(?3,cutoff),?4 FROM metadata WHERE cutoff < ?4",
            params![alias, group, gap.start, gap.end],
        )?;
        Ok(())
    }

    pub(super) fn clear(&mut self, cutoff: i64) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute_batch(
            "DELETE FROM runs; DELETE FROM states; DELETE FROM traffic; DELETE FROM truncations;",
        )?;
        tx.execute(
            "UPDATE metadata SET legacy=0,cutoff=max(cutoff,?)",
            [cutoff],
        )?;
        tx.commit()?;
        self.db
            .execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(())
    }
}
