use super::*;
use crate::{model::Snapshot, settings::IgnoreRule};
use gpui_kit::{
    assets::IconName,
    component::{
        Icon, Sizable,
        button::{Button, ButtonVariants},
    },
};

pub(super) fn tabs(running: String, count: usize, ignored: bool, cx: &Context<Fleetop>) -> Div {
    let p = palette(cx);
    row()
        .rounded(dp(8.))
        .bg(rgb(p.panel))
        .border_1()
        .border_color(rgb(p.line))
        .children(
            [running, format!("{count} ignored")]
                .into_iter()
                .enumerate()
                .map(|(i, label)| {
                    let is_ignored_tab = i == 1;
                    Button::new(("process-tab", i))
                        .small()
                        .ghost()
                        .label(label)
                        .when(is_ignored_tab, |b| b.icon(Icon::new(IconName::EyeOff)))
                        .when(is_ignored_tab == ignored, |b| b.bg(rgb(p.highlight)))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            if let Some(detail) = app.overlays.detail_mut() {
                                detail.table.ignored = is_ignored_tab;
                                cx.notify();
                            }
                        }))
                }),
        )
}

pub(super) fn action(id: usize, rule: IgnoreRule, ignore: bool, cx: &Context<Fleetop>) -> Button {
    Button::new((if ignore { "ignore" } else { "unignore" }, id))
        .small()
        .label(if ignore { "Ignore process" } else { "Unignore" })
        .when(ignore, |b| {
            b.icon(Icon::new(IconName::EyeOff))
                .tooltip("Ignore this user's exact command on this host, including future runs")
        })
        .when(!ignore, |b| b.ghost())
        .on_click(cx.listener(move |app, _, _, cx| {
            cx.stop_propagation();
            let Some(detail) = app.overlays.detail_mut() else {
                return;
            };
            let alias = &detail.alias;
            app.sessions
                .set_ignored(&mut app.layout, alias, &rule, ignore);
            if app.layout.ignored(alias).is_empty() {
                detail.table.ignored = false;
            }
            app.motion.invalidate(alias);
            app.layout.save();
            cx.notify();
        }))
}

#[derive(Debug, PartialEq)]
enum Status<'a> {
    Running(&'a str),
    NotRunning,
    Unknown,
}

fn status<'a>(host: &'a Snapshot, rule: &IgnoreRule) -> Status<'a> {
    let Some(jobs) = host.processes.as_ref().filter(|_| host.live()) else {
        return Status::Unknown;
    };
    if let Some(command) = host
        .ignored_processes
        .iter()
        .find(|job| rule.matches(job))
        .and_then(|job| job.command_text())
    {
        return Status::Running(command);
    }
    // A conditions query can fail even when the inventory and process list succeeded.
    let missing_inventory = host
        .vendor_errors
        .iter()
        .any(|vendor| !host.gpus.iter().any(|g| g.id.vendor == *vendor));
    if missing_inventory
        || host.gpus.iter().any(|g| !g.processes_complete)
        || jobs.iter().any(|job| rule.could_match(job))
    {
        return Status::Unknown;
    }
    Status::NotRunning
}

pub(super) fn render(
    host: &Snapshot,
    rules: &[IgnoreRule],
    users: &metrics::UserColors,
    width: f32,
    cx: &Context<Fleetop>,
) -> impl IntoElement {
    let p = palette(cx);
    let line = || row().gap(dp(10.)).px(dp(14.));
    let cell = |width| div().w(dp(width)).flex_shrink_0().truncate();
    let header = line()
        .h(dp(34.))
        .bg(rgb(p.raised))
        .text_color(rgb(p.muted))
        .text_size(dp(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .child(cell(124.).child("USER"))
        .child(cell(128.).child("PROGRAM"))
        .child(cell(100.).child("STATUS"))
        .child("LIVE COMMAND");
    let body = panel(p)
        .p_0()
        .gap_0()
        .w(dp(width.max(700.)))
        .overflow_hidden()
        .child(header)
        .children(rules.iter().enumerate().map(|(i, rule)| {
            let (state, color, command) = match status(host, rule) {
                Status::Running(command) => ("Running", p.online, command),
                Status::NotRunning => ("Not running", p.muted, "—"),
                Status::Unknown => ("Unknown", p.muted, "—"),
            };
            line()
                .py(dp(9.))
                .border_t_1()
                .border_color(rgb(p.line))
                .text_size(dp(12.))
                .child(cell(124.).flex().child(user(&rule.user, host, users, p)))
                .child(cell(128.).font_family(MONO).child(rule.program.clone()))
                .child(cell(100.).text_color(rgb(color)).child(state))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_family(MONO)
                        .child(command.to_owned()),
                )
                .child(action(i, rule.clone(), false, cx))
        }));
    div().id("ignored-scroll").overflow_x_scroll().child(body)
}

#[cfg(test)]
mod tests {
    use super::{IgnoreRule, Status, status};
    use crate::model::Process;

    #[test]
    fn ignored_command_is_only_shown_while_running() {
        let mut host = crate::monitor::sample_frame(
            b"@fleetop:gpu
0,A100,0,8,81920
@fleetop:gpu-status 0
@fleetop:process
gpu 0
job 0 8 8
ps 8 root 0 100
args 8 42 586f7267003a3000
@fleetop:conditions
query-failed
@fleetop:end
",
        );
        let job = host.processes.as_mut().unwrap().pop().unwrap();
        let rule = IgnoreRule::from_process(&job).unwrap();
        host.ignored_processes.push(job);
        assert_eq!(status(&host, &rule), Status::Running("Xorg :0"));
        host.ignored_processes.clear();
        assert_eq!(status(&host, &rule), Status::NotRunning);
        let job = host.processes.as_mut().unwrap();
        job.push(Process {
            user: Some("root".into()),
            ..Default::default()
        });
        assert_eq!(status(&host, &rule), Status::Unknown);
        host.processes = None;
        assert_eq!(status(&host, &rule), Status::Unknown);
    }
}
