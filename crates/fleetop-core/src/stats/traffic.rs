use super::{Range, Store, date};
use anyhow::Result;
use rusqlite::params;

#[derive(Default, Debug, PartialEq)]
pub(super) struct Counters {
    pub upload: u64,
    pub download: u64,
    pub interruptions: u64,
}

// Full hours use the counters alone. Keep compact event offsets so that
// a comparison ending at 09:17 doesn't include traffic up to 10:00.
fn encode(value: usize, out: &mut Vec<u8>) {
    let mut n = value;
    while n >= 128 {
        out.push((n as u8) | 128);
        n >>= 7;
    }
    out.push(n as u8);
}

fn decode(input: &mut &[u8]) -> Result<u64> {
    let mut n = 0;
    for shift in (0..64).step_by(7) {
        let Some((&b, rest)) = input.split_first() else {
            break;
        };
        *input = rest;
        n |= u64::from(b & 127) << shift;
        if b < 128 {
            return Ok(n);
        }
    }
    anyhow::bail!("Invalid traffic record")
}

fn partial(mut events: &[u8], start: i64, range: Range) -> Result<Counters> {
    let mut result = Counters::default();
    while !events.is_empty() {
        let Some((header, rest)) = events.split_first_chunk::<2>() else {
            anyhow::bail!("Invalid traffic record")
        };
        events = rest;
        let tag = u16::from_le_bytes(*header);
        let at = start + i64::from(tag >> 3);
        let include = at >= range.start && at < range.end;
        for (flag, counter) in [
            (1, &mut result.upload),
            (2, &mut result.download),
            (4, &mut result.interruptions),
        ] {
            if tag & flag != 0 {
                let n = decode(&mut events)?;
                if include {
                    *counter = counter.saturating_add(n);
                }
            }
        }
    }
    Ok(result)
}

impl Store {
    pub(crate) fn traffic(
        &self,
        alias: &str,
        group: &str,
        now: i64,
        up: usize,
        down: usize,
        breaks: u32,
    ) -> Result<()> {
        let start = now.div_euclid(3600) * 3600;
        let mut tag = ((now - start) as u16) << 3;
        let mut events = vec![0, 0];
        for (flag, n) in [(1, up), (2, down), (4, breaks as usize)] {
            if n > 0 {
                tag |= flag;
                encode(n, &mut events);
            }
        }
        events[..2].copy_from_slice(&tag.to_le_bytes());
        self.db.execute(
            "INSERT INTO traffic VALUES(?,?,?,?,?,?,?,?,?)
  ON CONFLICT(alias,team,day,bucket) DO UPDATE SET
  up=up+excluded.up,down=down+excluded.down,breaks=breaks+excluded.breaks,
  events=CAST(events || excluded.events AS BLOB)",
            params![
                alias,
                group,
                date(now),
                start,
                now,
                up as i64,
                down as i64,
                breaks,
                events
            ],
        )?;
        Ok(())
    }

    pub(super) fn transfers(
        &self,
        range: Range,
        mut visit: impl FnMut(&str, &str, &str, Counters),
    ) -> Result<()> {
        let mut stmt = self.db.prepare(
            "SELECT alias,team,day,up,down,breaks,bucket,
  CASE WHEN bucket<?1 OR bucket+3600>?2 THEN events END
  FROM traffic WHERE bucket>?1-3600 AND bucket<?2",
        )?;
        let mut rows = stmt.query([range.start, range.end])?;
        while let Some(r) = rows.next()? {
            let count = if let Some(events) = r.get::<_, Option<Vec<u8>>>(7)? {
                partial(&events, r.get(6)?, range)?
            } else {
                Counters {
                    upload: r.get::<_, i64>(3)? as u64,
                    download: r.get::<_, i64>(4)? as u64,
                    interruptions: r.get::<_, i64>(5)? as u64,
                }
            };
            if count != Counters::default() {
                visit(
                    r.get_ref(0)?.as_str()?,
                    r.get_ref(1)?.as_str()?,
                    r.get_ref(2)?.as_str()?,
                    count,
                );
            }
        }
        Ok(())
    }
}
