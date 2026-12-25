use crate::{
    Options,
    output::{self, Error},
};
use fleetop_core::{
    daemon::{Device, DeviceDetails, Status},
    model::{Cause, Measurement, Occupancy},
};
use serde::Serialize;

pub(super) const HELP: &str = "List accelerators, their users and hardware readings.

Usage: fleetop devices [OPTIONS] [ALIAS...]

Arguments:
  ALIAS...          SSH aliases (default: all unhidden servers)

Options:
  --group NAME      Select an original group. Repeat to combine groups.
                    Cannot be used with aliases.
  --pinned          Limit the selection to pinned servers
{filter_help}
  --model TEXT      Match part of the model only, ignoring case
  --state STATE     Select free, taken or unknown devices
{watch_help}
  --fresh           Wait for a completed sample after this request
  --timeout SEC     Maximum wait across servers, positive seconds (default: 15)
                    Both options apply to the first round of a watch.
  --require-match   Exit with code 5 instead of 0 when no devices match
  --json            Print complete results as JSON, including diagnostics
  --wide            Show untruncated user memory, oldest job age and sensors
  --no-color        Disable terminal color (also set NO_COLOR)
  -h, --help        Show this guide

Matching devices keep all co-users. Starts background monitoring for all unhidden servers. Reuses connected
samples up to 15 seconds old. Free requires complete process visibility, no
non-ignored jobs and no positive utilization. Ignored jobs count toward measured
memory but not user totals. A trailing + marks partial memory. An em dash
means unavailable. Memory is used/total in MiB; job age is in seconds.

Examples:
  fleetop devices --wide
  fleetop devices train eval --fresh --json
  fleetop devices train --watch --count 10";

#[derive(Serialize)]
pub(super) struct Row<'a> {
    alias: &'a str,
    #[serde(flatten)]
    device: &'a Device,
    #[serde(flatten)]
    details: &'a DeviceDetails,
}

pub(super) fn value(number: Option<impl ToString>) -> String {
    number.map_or_else(|| "—".into(), |n| n.to_string())
}

impl Row<'_> {
    fn users(&self, wide: bool) -> Option<String> {
        self.details.users.as_ref().map(|users| {
            let mut names: Vec<_> = users
                .iter()
                .map(|(name, usage)| {
                    if !wide {
                        return name.clone();
                    }
                    let partial = if usage.memory_mib.is_some() && !usage.memory_complete {
                        "+"
                    } else {
                        ""
                    };
                    format!(
                        "{name}: {}{partial} MiB, {}s",
                        value(usage.memory_mib),
                        value(usage.oldest_process_seconds)
                    )
                })
                .collect();
            if !self.details.users_complete {
                names.push("partial".into());
            }
            if names.is_empty() && self.device.occupancy == Occupancy::Taken {
                return "—".into();
            }
            if names.is_empty() {
                return "none".into();
            }
            names.join(", ")
        })
    }

    pub(super) fn attribution(&self) -> [Option<String>; 3] {
        [
            Some(self.device.vendor.device_label(&self.device.id)),
            self.users(true),
            self.details.unattributed_mib.map(|n| n.to_string()),
        ]
    }

    fn usage(&self, wide: bool) -> [Option<String>; 8] {
        let d = self.device;
        let state = match d.occupancy {
            Occupancy::Free => "free",
            Occupancy::Taken => "taken",
            Occupancy::Unknown => "unknown",
        };
        [
            Some(self.alias.into()),
            Some(d.vendor.device_label(&d.id)),
            Some(d.model.clone()),
            Some(state.into()),
            d.utilization_percent.map(|n| format!("{n}%")),
            Some(format!(
                "{}/{}",
                value(d.memory.used_mib),
                value(d.memory.total_mib)
            )),
            self.users(wide),
            Some(self.details.ignored_process_count.to_string()),
        ]
    }

    fn sensors(&self) -> [Option<String>; 8] {
        let data = self.details;
        let sensor = |measurement, reading: String| {
            if data
                .diagnostics
                .iter()
                .any(|d| d.measurement == measurement && d.code == Cause::Unsupported)
            {
                "unsupported".into()
            } else {
                reading
            }
        };
        [
            Some(self.alias.into()),
            Some(self.device.vendor.device_label(&self.device.id)),
            Some(sensor(Measurement::Temperature, value(data.temperature_c))),
            Some(format!(
                "{}/{}",
                sensor(Measurement::Power, value(data.power_w)),
                sensor(Measurement::PowerLimit, value(data.power_limit_w))
            )),
            Some(sensor(Measurement::Fan, value(data.fan_percent))),
            Some(sensor(
                Measurement::CoreClock,
                value(data.compute_clock_mhz),
            )),
            Some(sensor(
                Measurement::MemoryClock,
                value(data.memory_clock_mhz),
            )),
            data.mig_enabled
                .map(|on| if on { "on" } else { "off" }.into()),
        ]
    }
}

pub(super) fn rows(status: &Status) -> Vec<Row<'_>> {
    status
        .devices()
        .map(|(s, device, details)| Row {
            alias: &s.alias,
            device,
            details,
        })
        .collect()
}

pub(super) fn report(options: &Options, status: &Status, outcome: &str, errors: &[Error]) {
    let rows = rows(status);
    if options.json {
        let servers: Vec<_> = status.servers.iter().map(|s| serde_json::json!({
            "alias":s.alias, "state":s.state, "stale":s.stale, "last_sample_at":s.last_sample_at,
            "age_seconds":s.age_seconds, "retries_exhausted":s.retries_exhausted,
            "retry_in_seconds":s.retry_in_seconds,
            "diagnostics":status.device_diagnostics(&s.alias).iter().filter(|d| d.index.is_none()).collect::<Vec<_>>()
        })).collect();
        output::report(
            "devices",
            outcome,
            serde_json::json!({"devices": rows, "servers":servers}),
            errors,
        );
        return;
    }
    render(options, &rows);
}

pub(super) fn render(options: &Options, rows: &[Row<'_>]) {
    let usage: Vec<_> = rows.iter().map(|r| r.usage(options.wide)).collect();
    output::table(
        options,
        [
            "Alias", "Device", "Model", "State", "Util", "MiB", "Users", "Ignored",
        ],
        usage.iter().map(|r| r.each_ref().map(Option::as_deref)),
    );
    if options.wide {
        let sensors: Vec<_> = rows.iter().map(Row::sensors).collect();
        output::table(
            options,
            [
                "Alias",
                "Device",
                "°C",
                "Power/limit W",
                "Fan %",
                "Compute MHz",
                "Memory MHz",
                "MIG",
            ],
            sensors.iter().map(|r| r.each_ref().map(Option::as_deref)),
        );
    }
}
