use super::{
    super::devices::value,
    cards::{fit, health, memory},
    detail::{percent, spark, wrap},
    *,
};
use fleetop_core::{
    daemon::{Server, State},
    model::Cpu,
};

fn heat(percent: Option<u8>) -> Span<'static> {
    match percent {
        None => "·".dark_gray(),
        Some(0..=24) => "░".light_blue(),
        Some(25..=49) => "▒".light_cyan(),
        Some(50..=74) => "▓".yellow(),
        Some(_) => "█".light_red(),
    }
}

fn usage(cpu: &Cpu) -> String {
    let used = value(cpu.used_cores.map(|n| format!("{n:.1}")));
    format!("{used}/{} cores", value(cpu.cores))
}

fn trend(cpu: &Cpu, width: usize) -> Line<'static> {
    let start = cpu.trend.len().saturating_sub(width.saturating_sub(6));
    let bars: String = cpu.trend[start..].iter().copied().map(spark).collect();
    Line::from(format!("Trend {bars}")).light_blue()
}

pub(super) fn detail(
    server: &Server,
    login: Option<&str>,
    width: usize,
    add: &mut impl FnMut(Line<'static>),
) {
    let Some(cpu) = &server.cpu else {
        add(Line::from("CPU readings unavailable").dark_gray());
        return;
    };
    add(Line::from(format!("{}  {}", value(cpu.model.as_ref()), usage(cpu))).bold());
    add(trend(cpu, width));
    for cores in cpu.logical.chunks((width / 16).max(1)) {
        let mut row = Line::default();
        for core in cores {
            row.push_span(heat(core.percent));
            row.push_span(fit(
                &format!(" CPU {}: {}", core.id, percent(core.percent)),
                15,
            ));
        }
        add(row);
    }
    add(Line::from("PROCESSES · 100% = 1 core").light_cyan().bold());
    let Some(processes) = &cpu.processes else {
        add("Processes unavailable".into());
        return;
    };
    if processes.is_empty() {
        add("No visible processes".into());
        return;
    }
    add("     CPU      PID  USER          PROGRAM".into());
    for p in processes {
        let pct = value(p.percent.map(|n| format!("{n:.1}%")));
        add(Line::from(vec![
            format!("{pct:>8}  {:>7}  ", p.pid).into(),
            format!("{:<12}  ", detail::user(&p.user, login)).fg(login_color(&p.user)),
            p.program.clone().into(),
        ]));
    }
}

pub(super) fn card(
    app: &App,
    s: &Server,
    width: u16,
    devices: String,
    login: Option<&str>,
) -> Tile {
    let mut tile = Tile::new(Key::server(&s.alias), width);
    let w = usize::from(width - 2);
    let title = app.label(&s.alias);
    if s.state != State::Online || s.error.is_some() || s.stale {
        tile.lines
            .push(Line::from(format!("{title} · {}", health(s))).light_yellow());
        if let Some(error) = &s.error {
            tile.lines.push(Line::from(error.clone()).light_red());
        }
        return tile;
    }
    let overview = app.prefs.overview;
    let cpu = s.cpu.as_ref();
    let model = cpu.and_then(|c| c.model.as_deref()).unwrap_or_default();
    tile.lines.push(
        Line::from(if overview {
            title
        } else {
            format!("{title}  {model}")
        })
        .bold(),
    );
    let total = percent(s.cpu_percent);
    let ram = memory(&s.memory);
    if overview || cpu.is_none() {
        tile.lines.push(format!("CPU {total}  RAM {ram}").into());
    }
    let Some(cpu) = cpu else {
        tile.lines
            .push(Line::from("Core readings unavailable").dark_gray());
        return tile;
    };
    if !overview {
        tile.lines
            .push(format!("CPU {total}  {}", usage(cpu)).into());
    }
    let readings = cpu.peaks(if overview { w } else { cpu.logical.len() });
    for (i, core) in readings.enumerate() {
        let x = i % w;
        if x == 0 {
            tile.lines.push(Line::default());
        }
        tile.lines.last_mut().unwrap().push_span(heat(core.percent));
        let label = if core.first == core.last {
            format!("CPU {}", core.first)
        } else {
            format!("CPU {}–{} · peak", core.first, core.last)
        };
        tile.tips.push((
            Rect::new(x as u16, tile.lines.len() as u16 - 1, 1, 1),
            format!("{} · {label} · {}", s.alias, percent(core.percent)),
        ));
    }
    if cpu.logical.is_empty() {
        tile.lines
            .push(Line::from("Core readings unavailable").dark_gray());
    }
    if !overview {
        tile.lines.push(trend(cpu, w));
        let mut line = Line::from(format!("RAM {ram} "));
        line.spans.extend(cards::bar(
            &app.gauge(&s.alias, None, &s.memory),
            None,
            w.saturating_sub(line.width()),
        ));
        tile.lines.push(line);
        let mut top = Line::from("Top (cores)  ");
        for (name, cores) in &cpu.top {
            top.push_span(
                format!("{} {cores:.1}  ", detail::user(name, login)).fg(login_color(name)),
            );
        }
        if !cpu.top.is_empty() {
            wrap(&mut tile.lines, top, w);
        }
        if !devices.is_empty() {
            let state = health(s);
            tile.lines.push(
                format!(
                    "{} {state}",
                    fit(devices.trim(), w.saturating_sub(state.len() + 1))
                )
                .into(),
            );
        }
    }
    tile
}
