use super::frame::Decoder;
use crate::model::{ProcessCommand, Snapshot};
use time::{Duration, OffsetDateTime};

// One template per change of inventory, attribution or visibility. Never
// feed archived samples into the live frame decoder or alert confirmation.
pub(crate) struct History {
    anchor: OffsetDateTime,
    template: Snapshot,
    slots: Vec<bool>,
    points: Vec<String>,
}

impl History {
    pub(crate) fn visit(&mut self, mut record: impl FnMut(&mut Snapshot)) {
        for point in &self.points {
            let mut fields = point.split_ascii_whitespace();
            let Some(ms) = fields
                .next()
                .and_then(|s| s.parse::<i64>().ok())
                .filter(|n| *n >= 0)
            else {
                continue;
            };
            let Some(at) = self.anchor.checked_add(Duration::milliseconds(ms)) else {
                continue;
            };
            if at > OffsetDateTime::now_utc() {
                continue;
            }
            let sample = &mut self.template;
            sample.last_seen = Some(at);
            sample.cpu_percent = fields
                .next()
                .and_then(|s| s.parse().ok())
                .filter(|v| *v <= 100);
            if fields.clone().count() != self.slots.len() {
                continue;
            }
            let kept = fields
                .zip(&self.slots)
                .filter_map(|(field, keep)| keep.then_some(field));
            for (g, field) in sample.gpus.iter_mut().zip(kept) {
                let mut values = field.split(',');
                g.utilization = values
                    .next()
                    .and_then(|s| s.parse::<f64>().ok())
                    .filter(|n| (0.0..=100.0).contains(n))
                    .map(|n| (n.round() as u8).max(u8::from(n > 0.)));
                g.memory.used_mib = values.next().and_then(|s| s.parse().ok());
                g.temperature_c = values.next().and_then(|s| s.parse().ok());
                g.power_w = values
                    .next()
                    .and_then(|s| s.parse::<f32>().ok())
                    .filter(|n| n.is_finite() && *n >= 0.);
            }
            record(sample);
        }
    }
}

pub(super) struct Archive<'a> {
    anchor: OffsetDateTime,
    decoder: Decoder<'a>,
    digests: Vec<(u32, [u8; 32])>,
    batch: Option<Box<History>>,
    points: bool,
    uptime: i64,
    pub truncated: Option<crate::stats::Range>,
}

impl<'a> Archive<'a> {
    pub fn new(alias: &'a str, user: &'a str, line: &str) -> Option<Self> {
        let (ticket, uptime) = line.split_once(' ')?;
        let ticket = OffsetDateTime::from_unix_timestamp_nanos(ticket.parse().ok()?).ok()?;
        let uptime = uptime.parse::<i64>().ok().filter(|n| *n >= 0)?;
        Some(Self {
            anchor: ticket.checked_sub(Duration::milliseconds(uptime))?,
            decoder: Decoder::new(alias, user),
            digests: Vec::new(),
            batch: None,
            points: false,
            uptime,
            truncated: None,
        })
    }
    pub fn read(&mut self, line: String) -> Option<Box<History>> {
        match line.as_str() {
            "@fleetop:state" => {
                self.points = false;
                self.digests.clear();
                return self.batch.take();
            }
            "@fleetop:points" => self.points = true,
            _ if let Some(interval) = line.strip_prefix("@fleetop:truncated ") => {
                let (start, end) = interval.split_once(' ')?;
                let at = |s: &str| {
                    let ms = s
                        .parse::<i64>()
                        .ok()
                        .filter(|n| (0..=self.uptime).contains(n))?;
                    Some(
                        self.anchor
                            .checked_add(Duration::milliseconds(ms))?
                            .unix_timestamp(),
                    )
                };
                let (start, end) = (at(start)?, at(end)?);
                if start < end {
                    self.truncated = Some(crate::stats::Range { start, end });
                }
            }
            _ if self.points => {
                if let Some(batch) = &mut self.batch
                    && batch.points.len() < 360
                {
                    batch.points.push(line)
                }
            }
            _ if let Some(hash) = line.strip_prefix("digest ") => {
                let (pid, hex) = hash.split_once(' ')?;
                if hex.len() == 64 && hex.is_ascii() {
                    let mut bytes = [0; 32];
                    for (byte, pair) in bytes.iter_mut().zip(hex.as_bytes().as_chunks::<2>().0) {
                        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
                    }
                    self.digests.push((pid.parse().ok()?, bytes));
                }
            }
            _ => {
                let (mut template, slots) = self.decoder.read_template(&line)?;
                for (pid, hash) in self.digests.drain(..) {
                    if let Some(job) = template
                        .processes
                        .iter_mut()
                        .flatten()
                        .find(|p| p.pid == pid)
                    {
                        job.command = Some(ProcessCommand {
                            text: String::new(),
                            program: None,
                            hash,
                        });
                    }
                }
                self.batch = Some(Box::new(History {
                    anchor: self.anchor,
                    template,
                    slots,
                    points: Vec::new(),
                }));
            }
        }
        None
    }
    pub fn finish(self) -> Option<Box<History>> {
        self.batch
    }
}
