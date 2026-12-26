use super::summary::{ram_panel, value};
use super::*;
use crate::ui::{cpu, metrics::percent};

pub(super) fn detail(
    host: &Snapshot,
    shown: &Snapshot,
    width: f32,
    session: Option<&metrics::UserColors>,
    cx: &Context<Fleetop>,
) -> Div {
    let p = palette(cx);
    let cpu = panel(p)
        .child(label("CPU · 60s", p))
        .child(
            row()
                .gap(dp(8.))
                .child(value(percent(shown.cpu_percent)))
                .child(div().flex_1().h(dp(28.)).child(chart::chart(
                    &host.cpu_history,
                    None,
                    p.mine,
                ))),
        )
        .child(cpu::usage(host));
    let ram = ram_panel(shown, p);
    let load = panel(p)
        .child(label("LOAD · 1 MIN", p))
        .child(value(
            shown
                .load
                .map_or_else(|| "—".to_owned(), |n| format!("{n:.2}")),
        ))
        .children(host.cores.map(|n| format!("{n} threads")));
    let logical = &host.cpu.logical;
    let grid = panel(p)
        .child(cpu::map(shown, cpu::Heatmap::Detail, p))
        .when_some(logical.first().zip(logical.last()), |v, (first, last)| {
            v.child(
                row()
                    .justify_between()
                    .text_size(dp(11.))
                    .text_color(rgb(p.muted))
                    .child(format!("CPU {}", first.id))
                    .child(format!("CPU {}", last.id)),
            )
        });
    let body = div()
        .child(
            div()
                .grid()
                .grid_cols(if width >= 620. { 3 } else { 1 })
                .gap(dp(10.))
                .children([cpu, ram, load]),
        )
        .when_some(session, |body, colors| {
            body.child(
                div()
                    .mt(dp(10.))
                    .grid()
                    .grid_cols(if width >= 410. { 2 } else { 1 })
                    .gap(dp(10.))
                    .children(summary::session_panels(host, colors, p)),
            )
        })
        .child(heading("Logical CPUs", p).child(cpu::legend(false, p)))
        .child(grid);
    let Some(tasks) = &host.cpu.processes else {
        return body
            .child(heading("Processes", p))
            .child("Process readings unavailable");
    };
    let count = tasks.len();
    let alias = host.alias.clone();
    let entity = cx.entity();
    let table = uniform_list("cpu-processes", count, move |range, _, cx| {
        let app = entity.read(cx);
        let Some(h) = app.sessions.hosts().find(|h| h.alias == alias) else {
            return vec![];
        };
        let Some(rows) = h.cpu.processes.as_ref() else {
            return vec![];
        };
        range
            .filter_map(|i| rows.get(i))
            .map(|task| {
                let color = app.motion.users.color(&task.user, &h.ssh_user, p);
                let login = if task.user == h.ssh_user {
                    "You"
                } else {
                    &task.user
                };
                columns(
                    row()
                        .gap(dp(6.))
                        .child(dot(color))
                        .child(div().truncate().child(login.to_owned())),
                    task.pid.to_string(),
                    task.percent
                        .map_or_else(|| "—".into(), |n| format!("{n:.1}%")),
                    task.program.clone(),
                )
                .border_t_1()
                .border_color(rgb(p.line))
                .hover(move |s| s.bg(rgb(p.raised)))
            })
            .collect()
    })
    .h(dp(28. * count.min(16) as f32))
    .w_full();
    body.child(heading("Processes", p).child(format!("{count} visible")))
        .child(
            panel(p)
                .child(
                    columns(
                        div().child("User"),
                        "PID".into(),
                        "CPU ↓".into(),
                        "Command".into(),
                    )
                    .text_color(rgb(p.muted)),
                )
                .child(table),
        )
}

fn columns(user: Div, pid: String, cpu: String, program: String) -> Div {
    row()
        .w_full()
        .h(dp(28.))
        .gap(dp(10.))
        .text_size(dp(12.))
        .child(user.flex_1().min_w_0())
        .child(div().w(dp(64.)).font_family(MONO).child(pid))
        .child(div().w(dp(76.)).text_right().font_family(MONO).child(cpu))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(MONO)
                .child(program),
        )
}
