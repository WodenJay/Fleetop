use super::super::devices::value;
use fleetop_core::{
    daemon::{DeviceDetails, HistoryPoint, State, Status},
    model::{Memory, Occupancy},
};
use ratatui::{
    style::{Color, Style, Stylize},
    text::{Line, Span},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

pub(super) fn lines(
    status: &Status,
    width: u16,
    full_command: bool,
    cpu: bool,
) -> Vec<Line<'static>> {
    let Some(server) = status.servers.first() else {
        return vec![];
    };
    let mut rows = Vec::new();
    let mut add = |line: Line<'static>| wrap(&mut rows, line, usize::from(width));
    let state = match server.state {
        State::Online => "Online",
        State::Connecting => "Connecting",
        State::NeverSampled => "Never sampled",
        State::Unreachable => "Unreachable",
        State::Stale => "Stale",
    };
    let mut label = state.to_string();
    if server.stale && server.state != State::Stale {
        label.push_str(" · Stale");
    }
    if let Some(age) = server.age_seconds {
        label.push_str(&format!(" · Sample {age:.1}s ago"));
    }
    let live = server.state == State::Online && !server.stale && server.error.is_none();
    add(Line::from(label).bold().fg(if live {
        Color::LightGreen
    } else {
        Color::LightYellow
    }));
    if let Some(error) = &server.error {
        add(Line::from(error.clone()).light_red());
    }
    if let Some(seconds) = server.retry_in_seconds {
        add(format!("Retry in {seconds}s").into());
    } else if server.retries_exhausted {
        add("Retries exhausted".into());
    }
    let info = status.inspection.as_ref();
    let bar_width = usize::from(width.min(60));
    if live && let Some(info) = info {
        let (cpu, load) = if status.monitoring().cpu() {
            (
                format!("CPU {}   ", percent(server.cpu_percent)),
                format!(
                    "{} cores   Load {}   ",
                    value(info.cores.or_else(|| server.cpu.as_ref()?.cores)),
                    value(info.load)
                ),
            )
        } else {
            Default::default()
        };
        add(format!("{cpu}RAM {}", memory(&server.memory)).into());
        add(super::cards::bar(&server.memory, None, bar_width).into());
        add(format!("{load}Uptime {}", duration(info.uptime_seconds)).into());
        let logins = info.logged_in.as_ref().map(|names| {
            if names.is_empty() {
                "none".into()
            } else {
                names.join(", ")
            }
        });
        add(format!("Logged in: {}", value(logins)).into());
    }
    if cpu {
        if live {
            super::cpu::detail(
                server,
                status.ssh_user(&server.alias),
                width.into(),
                &mut add,
            );
        }
    } else {
        devices(status, width, full_command, live, &mut add);
    }
    if let Some(info) = info
        && let Some(note) = &info.note
    {
        add(Line::from("NOTE").light_cyan().bold());
        if let Some(at) = &info.note_updated_at {
            add(format!("Updated {at}").into());
        }
        for line in note.lines() {
            add(line.to_owned().into());
        }
    }
    rows
}

fn devices(
    status: &Status,
    width: u16,
    full_command: bool,
    live: bool,
    add: &mut impl FnMut(Line<'static>),
) {
    let server = &status.servers[0];
    let info = status.inspection.as_ref();
    let bar_width = usize::from(width.min(60));
    let diagnostics = status.device_diagnostics(&server.alias);
    for d in diagnostics.iter().filter(|d| d.code.is_failure()) {
        add(Line::from(d.message()).light_red());
    }
    let now = OffsetDateTime::now_utc();
    let columns = usize::from(width.saturating_sub(5).clamp(1, 60));
    let chart = |label, points: &[HistoryPoint]| {
        Line::from(format!("{label}  {}", trend(now, points, columns))).light_blue()
    };
    let history = info.and_then(|i| i.history.as_ref());
    if let Some(history) = history
        && (status.monitoring().cpu() || !history.devices.is_empty())
    {
        add(Line::from("HISTORY  Last 60s → now  (· missing)")
            .light_cyan()
            .bold());
        if status.monitoring().cpu() {
            add(chart("CPU", &history.cpu_percent));
        }
        for d in history.devices.iter().filter(|d| d.id.is_none()) {
            add(format!("{} (history only)", d.vendor.device_label(&d.physical)).into());
            add(chart("Use", &d.utilization_percent));
            add(chart("Mem", &d.memory_percent));
        }
    }
    let login = status.ssh_user(&server.alias);
    if live {
        add(Line::from("DEVICES").light_cyan().bold());
        if server.devices.is_empty() {
            add(if diagnostics.iter().any(|d| d.code.is_failure()) {
                "Unavailable"
            } else {
                "None detected"
            }
            .into());
        }
        for (_, device, details) in status.devices() {
            let (state, color) = match device.occupancy {
                Occupancy::Free => ("free", Color::LightGreen),
                Occupancy::Taken => ("taken", Color::LightCyan),
                Occupancy::Unknown => ("unknown", Color::LightYellow),
            };
            add(Line::from(format!(
                "{}  {}  {state}",
                device.vendor.device_label(&device.id),
                device.model
            ))
            .bold()
            .fg(color));
            add(format!(
                "Util {}   Memory {}",
                percent(device.utilization_percent),
                memory(&device.memory)
            )
            .into());
            add(super::cards::bar(&device.memory, Some(details), bar_width).into());
            if let Some(d) = history.and_then(|h| {
                h.devices
                    .iter()
                    .find(|d| d.vendor == device.vendor && d.id.as_ref() == Some(&device.id))
            }) {
                add(chart("Use", &d.utilization_percent));
                add(chart("Mem", &d.memory_percent));
            }
            for (name, usage) in details.users.iter().flatten() {
                let suffix = if usage.memory_mib.is_some() && !usage.memory_complete {
                    "+"
                } else {
                    ""
                };
                add(Line::from(format!(
                    "{}  {}{suffix} MiB  oldest {}",
                    user(name, login),
                    value(usage.memory_mib),
                    duration(usage.oldest_process_seconds)
                ))
                .fg(super::login_color(name)));
            }
            if details.users.is_none() {
                add(Line::from("Users unavailable").light_yellow());
            } else if !details.users_complete {
                add(Line::from("Partial user list").light_yellow());
            }
            if let Some(mib) = details.unattributed_mib.filter(|n| *n > 0) {
                add(format!("Unattributed: {mib} MiB").into());
            }
            if details.ignored_process_count > 0 {
                add(format!("Ignored processes: {}", details.ignored_process_count).into());
            }
            add(sensors(details).into());
        }
        add(
            Line::from(format!("PROCESSES · {}", server.process_visibility()))
                .light_cyan()
                .bold(),
        );
        if let Some(jobs) = &server.jobs {
            if jobs.is_empty() {
                add("No visible jobs".into());
            }
            for job in jobs {
                let name = job.user.as_deref();
                let label = value(name.map(|name| user(name, login)));
                add(Line::from(format!(
                    "PID {}  {label}  {}",
                    job.pid,
                    value(
                        job.command
                            .as_ref()
                            .filter(|_| full_command)
                            .or(job.program.as_ref())
                    )
                ))
                .bold()
                .fg(name.map_or(Color::Reset, super::login_color)));
                let cpu = if status.monitoring().cpu() {
                    format!("CPU {}  ", value(job.cpu_percent.map(|n| format!("{n}%"))))
                } else {
                    String::new()
                };
                add(format!(
                    "Running {}  {cpu}Memory {} MiB",
                    duration(job.runtime_seconds),
                    value(job.memory_mib)
                )
                .into());
                for d in &job.devices {
                    add(format!(
                        "{}  {} MiB",
                        d.vendor.device_label(&d.id),
                        value(d.memory_mib)
                    )
                    .into());
                }
            }
        }
    }
    for d in diagnostics.iter().filter(|d| !d.code.is_failure()) {
        add(Line::from(d.message()).light_yellow());
    }
}

pub(super) fn user(name: &str, login: Option<&str>) -> String {
    if Some(name) == login {
        format!("You ({name})")
    } else {
        name.to_owned()
    }
}

fn sensors(d: &DeviceDetails) -> String {
    let mut text = format!(
        "{}°C  Power {}/{} W  Fan {}  Core {} MHz  Mem {} MHz",
        value(d.temperature_c),
        value(d.power_w),
        value(d.power_limit_w),
        percent(d.fan_percent),
        value(d.compute_clock_mhz),
        value(d.memory_clock_mhz)
    );
    if let Some(enabled) = d.mig_enabled {
        text.push_str(if enabled { "  MIG on" } else { "  MIG off" });
    }
    text
}

pub(super) fn percent(n: Option<u8>) -> String {
    value(n.map(|n| format!("{n}%")))
}

fn duration(seconds: Option<u64>) -> String {
    value(seconds.map(|s| match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m {}s", s / 60, s % 60),
        _ => format!("{}h {}m", s / 3600, s / 60 % 60),
    }))
}

fn memory(m: &Memory) -> String {
    format!("{}/{} MiB", value(m.used_mib), value(m.total_mib))
}

pub(super) fn spark(value: Option<f32>) -> char {
    value.map_or('·', |v| {
        ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'][(v * 0.07).round().min(7.) as usize]
    })
}

fn trend(now: OffsetDateTime, points: &[HistoryPoint], columns: usize) -> String {
    let mut bars = vec!['·'; columns];
    for point in points {
        let Ok(at) = OffsetDateTime::parse(&point.timestamp, &Rfc3339) else {
            continue;
        };
        let age = (now - at).whole_seconds();
        if (0..60).contains(&age) {
            bars[columns - 1 - age as usize * columns / 60] = spark(point.value);
        }
    }
    bars.into_iter().collect()
}

pub(super) fn wrap(rows: &mut Vec<Line<'static>>, line: Line<'static>, width: usize) {
    if width == 0 {
        return;
    }
    if line.width() <= width {
        rows.push(line);
        return;
    }
    let mut row = Line::default();
    let mut used = 0;
    for span in &line.spans {
        let style = line.style.patch(span.style);
        for word in span.content.split_whitespace() {
            let word = Span::styled(word, style);
            if used > 0 && used + 1 + word.width() > width {
                rows.push(std::mem::take(&mut row));
                used = 0;
            }
            if used > 0 {
                row.push_span(" ");
                used += 1;
            }
            if word.width() <= width {
                used += word.width();
                row.push_span(Span::styled(word.content.into_owned(), style));
                continue;
            }
            for g in word.styled_graphemes(Style::default()) {
                let size = Span::raw(g.symbol).width();
                if size > width {
                    continue;
                }
                if used + size > width {
                    rows.push(std::mem::take(&mut row));
                    used = 0;
                }
                row.push_span(Span::styled(g.symbol.to_owned(), style));
                used += size;
            }
        }
    }
    rows.push(row);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn inspection() -> Status {
        serde_json::from_value(json!({
            "servers":[{"alias":"train","state":"online","stale":false,"memory":{},
                "devices":[],"jobs":[],"diagnostics":[],"retries_exhausted":false}],
            "inspection":{},"device_data":{},"has_free_evidence":false,"removed":[],
            "summary":{"online":1,"vendors":{},"unreachable":0},"groups":{},"users":{}
        }))
        .unwrap()
    }

    #[test]
    fn system_and_history_distinguish_zero_missing_and_full_usage() {
        use time::Duration;
        let mut status = inspection();
        let now = OffsetDateTime::now_utc();
        let point = |age, value: Option<f32>| json!({"timestamp":(now - Duration::seconds(age)).format(&Rfc3339).unwrap(),"value":value});
        status.servers[0].memory.used_mib = Some(1024);
        status.inspection = Some(serde_json::from_value(json!({"cores":48,"logged_in":["alice"],
            "history":{"cpu_percent":[point(5,Some(0.)),point(4,None),point(2,Some(100.))],"devices":[]}
        })).unwrap());
        let text = lines(&status, 80, false, false)
            .iter()
            .map(Line::to_string)
            .collect::<String>();
        assert!(text.contains("CPU —") && text.contains("1024/— MiB"));
        assert!(text.contains("48 cores") && text.contains("alice"));
        assert!(text.contains("▁··█"));
    }

    #[test]
    fn partial_device_shows_attribution_sensors_and_diagnostic() {
        let mut data = serde_json::to_value(inspection()).unwrap();
        data["servers"][0]["devices"] = json!([{"vendor":"amd","id":"7","model":"MI300","mine":true,
            "occupancy":"taken","memory":{"used_mib":300,"total_mib":600}}]);
        data["device_data"]["train"] = json!({"qualified":true,"ssh_user":"ana",
            "diagnostics":[{"vendor":"amd","measurement":"processes","code":"incomplete"}],
            "details":[{"processes_complete":false,"users_complete":false,"ignored_process_count":1,
            "users":{"ana":{"memory_complete":false,"memory_mib":100}},"unattributed_mib":200,
            "temperature_c":64,"diagnostics":[]}]});
        let status = serde_json::from_value(data).unwrap();
        let text = lines(&status, 80, false, false)
            .iter()
            .map(Line::to_string)
            .collect::<String>();
        for expected in [
            "AMD 7",
            "taken",
            "You",
            "ana",
            "100+ MiB",
            "200 MiB",
            "64°C",
            "limited visibility",
        ] {
            assert!(text.contains(expected), "{text} lacks {expected}");
        }
    }

    #[test]
    fn jobs_show_program_and_allocations_without_arguments() {
        let mut status = inspection();
        status.servers[0].jobs = Some(serde_json::from_value(json!([{
            "pid":456,"program":"trainer","command":"trainer --key SECRET","runtime_seconds":3670,
            "user":"ana","devices":[{"vendor":"ascend","id":"3","memory_mib":512}]
        }])).unwrap());
        let text = lines(&status, 42, false, false)
            .iter()
            .map(Line::to_string)
            .collect::<String>();
        for expected in ["456", "trainer", "1h 1m", "Ascend 3", "512 MiB"] {
            assert!(text.contains(expected));
        }
        assert!(!text.contains("SECRET"));
        assert!(
            lines(&status, 42, true, false)
                .iter()
                .any(|line| line.to_string().contains("SECRET"))
        );
    }

    #[test]
    fn stale_sample_keeps_note_and_retry_without_claiming_no_jobs() {
        let mut status = inspection();
        let server = &mut status.servers[0];
        server.state = State::Unreachable;
        server.stale = true;
        server.error = Some("SSH unreachable".into());
        server.retry_in_seconds = Some(12);
        status.inspection.as_mut().unwrap().note =
            Some("予約予約予約予約予約予約予約予約予約予約\nLab".into());
        let rows = lines(&status, 16, false, false);
        assert!(rows.iter().all(|row| row.width() <= 16));
        let text = rows.iter().map(Line::to_string).collect::<String>();
        assert!(text.contains("Stale") && text.contains("SSH unreachable") && text.contains("12s"));
        assert_eq!(text.matches('予').count(), 10);
        assert!(text.contains("Lab") && !text.contains("No visible jobs"));
    }
}
