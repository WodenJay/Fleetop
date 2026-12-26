use super::*;
use crate::{
    model::{Process, Snapshot},
    settings::IgnoreRule,
};
use std::collections::{BTreeSet, HashSet};

type Identity = (u32, Option<u64>);
trait ProcessRow {
    fn device_labels(&self, host: &Snapshot, expanded: bool) -> Vec<String>;
    fn identity(&self) -> Identity;
}

impl ProcessRow for Process {
    fn device_labels(&self, host: &Snapshot, expanded: bool) -> Vec<String> {
        let qualified = host.vendor_labels();
        self.devices
            .iter()
            .map(|d| {
                let name = if qualified {
                    d.id.vendor.device_label(&d.index)
                } else if expanded {
                    format!("GPU {}", d.index)
                } else {
                    d.index.clone()
                };
                if expanded {
                    format!("{name}: {}", metrics::allocation(d.mib))
                } else {
                    name
                }
            })
            .collect()
    }

    fn identity(&self) -> Identity {
        (self.pid, self.start_ticks)
    }
}

#[derive(Default, PartialEq, Clone, Copy, serde::Serialize, serde::Deserialize)]
enum Column {
    User,
    Pid,
    #[default]
    Gpu,
    Memory,
    Cpu,
    Runtime,
    Command,
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub(in crate::ui) struct Table {
    column: Column,
    descending: bool,
    expanded: HashSet<Identity>,
    pub(in crate::ui) ignored: bool,
    pub(super) show_ignored: bool,
}

impl Table {
    pub(super) fn hide_cpu(&mut self) {
        if self.column == Column::Cpu {
            self.sort_by(Column::Gpu);
        }
    }

    fn sort_by(&mut self, by: Column) {
        self.descending = if self.column == by {
            !self.descending
        } else {
            matches!(by, Column::Memory | Column::Cpu | Column::Runtime)
        };
        self.column = by;
    }
    fn toggle(&mut self, id: Identity) {
        if !self.expanded.remove(&id) {
            self.expanded.insert(id);
        }
    }
    fn rows<'a>(&self, host: &'a Snapshot) -> Vec<(&'a Process, bool, bool)> {
        let mut rows: Vec<_> = host
            .jobs(self.show_ignored)
            .map(|(p, ignored)| (p, self.expanded.contains(&p.identity()), ignored))
            .collect();
        fn device_key(d: &crate::model::DeviceUsage) -> (crate::model::Vendor, Option<u32>, &str) {
            (d.id.vendor, d.index.parse().ok(), &d.index)
        }
        rows.sort_by(|(a, ..), (b, ..)| {
            let order = match self.column {
                Column::User => a.user.cmp(&b.user),
                Column::Pid => a.pid.cmp(&b.pid),
                Column::Gpu => a
                    .devices
                    .iter()
                    .map(device_key)
                    .cmp(b.devices.iter().map(device_key)),
                Column::Memory => a.memory_mib().cmp(&b.memory_mib()),
                Column::Cpu => a
                    .cpu_percent
                    .partial_cmp(&b.cpu_percent)
                    .unwrap_or(std::cmp::Ordering::Equal),
                Column::Runtime => a.runtime_secs.cmp(&b.runtime_secs),
                Column::Command => a.command_text().cmp(&b.command_text()),
            };
            let directed = if self.descending {
                order.reverse()
            } else {
                order
            };
            directed.then_with(|| a.pid.cmp(&b.pid))
        });
        rows
    }
}

const CPU_WIDTH: f32 = 72.;
const COLUMN_GAP: f32 = 10.;
const COLUMNS: [(Column, &str, f32); 7] = [
    (Column::User, "USER", 124.),
    (Column::Pid, "PID", 68.),
    (Column::Gpu, "GPU", 90.),
    (Column::Memory, "GPU MEM", 96.),
    (Column::Cpu, "CPU", CPU_WIDTH),
    (Column::Runtime, "RUNTIME", 88.),
    (Column::Command, "COMMAND", 0.),
];

fn unavailable(host: &Snapshot) -> String {
    let reasons = host
        .diagnostics
        .iter()
        .filter(|d| d.measurement == crate::model::Measurement::Processes)
        .map(|d| d.message())
        .collect::<Vec<_>>();
    if !reasons.is_empty() {
        reasons.join(" · ")
    } else if host.vendor_labels() {
        "Device process data unavailable.".into()
    } else {
        "GPU process data unavailable.".into()
    }
}

fn process_count(host: &Snapshot, count: usize) -> String {
    let mut partial: BTreeSet<_> = host
        .gpus
        .iter()
        .filter(|g| !g.processes_complete)
        .map(|g| g.id.vendor)
        .collect();
    partial.extend(
        host.diagnostics
            .iter()
            .filter(|d| {
                d.measurement == crate::model::Measurement::Inventory && d.code.is_failure()
            })
            .map(|d| d.vendor),
    );
    if partial.is_empty() {
        return format!("{count} running");
    }
    let names = partial
        .into_iter()
        .map(|v| v.label())
        .collect::<Vec<_>>()
        .join(", ");
    format!("{count} visible · Partial: {names}")
}

fn cell(index: usize, qualified: bool) -> Div {
    let (column, _, width) = COLUMNS[index];
    let width = if qualified && column == Column::Gpu {
        175.
    } else {
        width
    };
    div()
        .min_w_0()
        .when(width == 0., |d| d.flex_1())
        .when(width > 0., |d| d.w(dp(width)).flex_shrink_0())
        .when((1..=5).contains(&index), |d| d.text_right())
        .truncate()
}

impl Table {
    pub(super) fn render(
        &self,
        host: &Snapshot,
        rules: &[IgnoreRule],
        users: &metrics::UserColors,
        width: f32,
        cpu: bool,
        cx: &Context<Fleetop>,
    ) -> Div {
        let colors = palette(cx);
        let qualified = host.vendor_labels();
        let mut title = heading("Processes", colors);
        if !rules.is_empty() {
            let running = host
                .processes
                .as_ref()
                .map_or_else(|| "Running".into(), |jobs| process_count(host, jobs.len()));
            title = title.child(ignored::tabs(running, rules.len(), self.ignored, cx));
            if self.ignored {
                return div()
                    .child(
                        title.child("Rules apply to the same user and exact command on this host"),
                    )
                    .child(ignored::render(host, rules, users, width, cx));
            }
            title = title.child(ignored::toggle(self.show_ignored, cx));
        }
        let Some(jobs) = host.processes.as_deref() else {
            return div().child(title).child(
                panel(colors)
                    .text_color(rgb(colors.muted))
                    .child(unavailable(host)),
            );
        };
        if rules.is_empty() {
            title = title.child(process_count(host, jobs.len()));
        }
        let rows = self.rows(host);
        if rows.is_empty() {
            return div()
                .child(title)
                .child(panel(colors).text_color(rgb(colors.muted)).child(
                    if !host.ignored_processes.is_empty() {
                        "All visible processes are ignored."
                    } else if qualified {
                        "No device processes on this host."
                    } else {
                        "No GPU processes on this host."
                    },
                ));
        }
        let columns = COLUMNS
            .iter()
            .enumerate()
            .filter(|(_, (column, ..))| cpu || *column != Column::Cpu);
        let header = row()
            .h(dp(34.))
            .px(dp(14.))
            .gap(dp(COLUMN_GAP))
            .bg(rgb(colors.raised))
            .text_size(dp(10.5))
            .font_weight(FontWeight::SEMIBOLD)
            .children(columns.map(|(i, &(by, label, _))| {
                let label = match (qualified, by) {
                    (true, Column::Gpu) => "DEVICE",
                    (true, Column::Memory) => "DEVICE MEM",
                    _ => label,
                };
                let selected = self.column == by;
                let suffix = if !selected {
                    ""
                } else if self.descending {
                    " ▼"
                } else {
                    " ▲"
                };
                cell(i, qualified)
                    .id(("sort", i))
                    .cursor_pointer()
                    .text_color(rgb(if selected { colors.text } else { colors.muted }))
                    .hover(move |d| d.text_color(rgb(colors.text)))
                    .child(format!("{label}{suffix}"))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        if let Some(detail) = app.overlays.detail_mut() {
                            detail.table.sort_by(by);
                            cx.notify();
                        }
                    }))
            }));
        let body = panel(colors)
            .p_0()
            .gap_0()
            .w(dp(width.max(if cpu {
                820.
            } else {
                820. - CPU_WIDTH - COLUMN_GAP
            })))
            .overflow_hidden()
            .child(header)
            .children(rows.into_iter().map(|(p, open, ignored)| {
                let rule = if ignored {
                    rules.iter().find(|rule| rule.matches(p))
                } else {
                    None
                };
                process(p, open, rule, host, users, cpu, cx)
            }));
        div()
            .child(title.child(if qualified {
                "Click a row for the full command and memory by device"
            } else {
                "Click a row for the full command and memory by GPU"
            }))
            .child(div().id("process-scroll").overflow_x_scroll().child(body))
    }
}

fn process(
    p: &Process,
    open: bool,
    rule: Option<&IgnoreRule>,
    host: &Snapshot,
    users: &metrics::UserColors,
    cpu: bool,
    cx: &Context<Fleetop>,
) -> impl IntoElement {
    let colors = palette(cx);
    let id = p.identity();
    let command = p.command_text().unwrap_or("—").to_owned();
    let qualified = host.vendor_labels();
    let devices = p
        .device_labels(host, false)
        .join(if qualified { ", " } else { "," });
    let cell = |i| cell(i, qualified);
    let cells = row()
        .gap(dp(COLUMN_GAP))
        .h(dp(36.))
        .font_family(MONO)
        .text_size(dp(12.))
        .child(cell(0).flex().child(match &p.user {
            Some(name) => user(name, host, users, colors),
            None => div().text_color(rgb(colors.muted)).child("—"),
        }))
        .child(
            cell(1)
                .text_color(rgb(colors.secondary))
                .child(p.pid.to_string()),
        )
        .child(cell(2).child(devices))
        .child(cell(3).child(metrics::allocation(p.memory_mib())))
        .when(cpu, |r| {
            r.child(
                cell(4).child(
                    p.cpu_percent
                        .map_or_else(|| "—".into(), |n| format!("{n:.1}%")),
                ),
            )
        })
        .child(cell(5).child(p.runtime_secs.map_or_else(|| "—".into(), duration)))
        .child(cell(6).child(if rule.is_some() {
            format!("Ignored · {command}")
        } else {
            command.clone()
        }));
    div()
        .id(("process", p.pid as usize))
        .cursor_pointer()
        .px(dp(14.))
        .border_t_1()
        .border_color(rgb(colors.line))
        .when(p.user.as_deref() == Some(host.ssh_user.as_str()), |r| {
            r.bg(rgb(colors.highlight))
                .border_l_2()
                .border_color(rgb(colors.mine))
        })
        .hover(move |d| d.bg(rgb(colors.line)))
        .child(cells)
        .when(open, |r| {
            r.child(
                div()
                    .pb(dp(12.))
                    .font_family(MONO)
                    .text_size(dp(12.))
                    .child(command)
                    .child(
                        row()
                            .mt(dp(5.))
                            .gap(dp(12.))
                            .flex_wrap()
                            .text_color(rgb(colors.secondary))
                            .children(p.device_labels(host, true))
                            .child(div().flex_1())
                            .when_some(
                                rule.cloned().or_else(|| {
                                    host.live().then(|| IgnoreRule::from_process(p)).flatten()
                                }),
                                |r, action| {
                                    r.child(ignored::action(
                                        p.pid as usize,
                                        action,
                                        rule.is_none(),
                                        cx,
                                    ))
                                },
                            ),
                    ),
            )
        })
        .on_click(cx.listener(move |app, _, _, cx| {
            if let Some(detail) = app.overlays.detail_mut() {
                detail.table.toggle(id);
                cx.notify();
            }
        }))
}

#[cfg(test)]
mod tests {
    use super::{Column, Process, ProcessRow, Table};

    #[test]
    fn incomplete_visibility_explains_an_unavailable_list() {
        let host = crate::monitor::sample_frame(b"@fleetop:gpu\n@fleetop:source amd\n0,MI250,0,0,65536\n@fleetop:gpu-status 0\n@fleetop:process\n@fleetop:end\n");
        assert_eq!(
            super::unavailable(&host),
            "AMD 0 processes: limited visibility"
        );
    }

    #[test]
    fn single_vendor_uses_binary_units_even_for_small_allocations() {
        let host = crate::monitor::sample_frame(
            b"@fleetop:gpu
0,H100,0,80,81920
@fleetop:gpu-status 0
@fleetop:process
job 0 42 80
gpu 0
@fleetop:system
MemTotal: 16777216 kB
MemAvailable: 8388608 kB
@fleetop:end\n",
        );
        let job = &host.processes.as_ref().unwrap()[0];
        assert_eq!(job.device_labels(&host, true), ["GPU 0: 80 MiB"]);
        assert_eq!(super::metrics::memory(&host.ram), "8/16 GiB");
        assert_eq!(
            super::metrics::memory(&host.gpus[0].memory),
            "80 MiB/80 GiB"
        );
    }

    #[test]
    fn shared_job_lists_each_vendor_and_only_reported_memory() {
        let host = crate::monitor::sample_frame(
            b"@fleetop:gpu
0,H100,0,1024,81920
@fleetop:gpu-status 0
@fleetop:process
job 0 10 1024
gpu 0
@fleetop:source amd
0,MI300X,0,-,-
@fleetop:gpu-status 0
@fleetop:process
job 0 10 -
@fleetop:end
",
        );
        assert_eq!(super::process_count(&host, 1), "1 visible · Partial: AMD");
        let job = &host.processes.as_ref().unwrap()[0];
        assert_eq!(job.device_labels(&host, false), ["NVIDIA 0", "AMD 0"]);
        assert_eq!(
            job.device_labels(&host, true),
            ["NVIDIA 0: 1.0 GiB", "AMD 0: —"]
        );
        assert_eq!(job.memory_mib(), None);
    }

    #[test]
    fn showing_ignored_jobs_keeps_usage_and_sort_order_without_counting_them() {
        let mut host = crate::monitor::sample_frame(b"@fleetop:gpu\n0,H100,0,90,81920\n@fleetop:gpu-status 0\n@fleetop:process\ngpu 0\njob 0 42 80\njob 0 43 10\nps 42 lee 2 30\nargs 42 1 7800\n@fleetop:end\n");
        let rule = super::IgnoreRule::from_process(&host.processes.as_ref().unwrap()[0]).unwrap();
        host.apply_rules(&[rule]);
        let mut table = Table::default();
        table.sort_by(Column::Memory);
        assert_eq!(table.rows(&host).len(), 1);
        table.show_ignored = true;
        let rows = table.rows(&host);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].0.memory_mib(), Some(80));
        assert!(rows[0].2 && !rows[1].2);
        assert!(!host.gpus[0].used_by("lee"));
    }

    #[test]
    fn sorting_uses_combined_memory_and_expansion_groups_physical_devices() {
        let host = crate::monitor::sample_frame(
            b"@fleetop:gpu
0, NVIDIA A100, [N/A], 700, 40960, Enabled
1, NVIDIA A100, 0, 200, 40960, Disabled
@fleetop:gpu-status 0
@fleetop:process
job 0 9 400
job 0 33 100
job 0 33 200
gpu 0
job 1 33 200
gpu 1
ps 33 lee 90.0 300
@fleetop:end
",
        );
        assert_eq!(super::process_count(&host, 2), "2 running");
        let mut table = Table::default();
        table.sort_by(Column::Memory);
        let rows = table.rows(&host);
        assert_eq!(rows[0].0.pid, 33);
        assert_eq!(rows[0].0.devices.len(), 2);
        assert_eq!(rows[0].0.devices[0].mib, Some(300));
        table.toggle(rows[0].0.identity());
        table.sort_by(Column::Memory);
        let rows = table.rows(&host);
        assert_eq!(rows[0].0.pid, 9);
        assert!(rows[1].1);
    }

    #[test]
    fn hiding_cpu_restores_device_order_without_changing_other_sorts() {
        let mut table = Table::default();
        table.sort_by(Column::Cpu);
        table.hide_cpu();
        assert!(table.column == Column::Gpu && !table.descending);
        table.sort_by(Column::Memory);
        table.hide_cpu();
        assert!(table.column == Column::Memory && table.descending);
    }

    #[test]
    fn stable_ties_and_expansion_survive_new_readings_and_changed_input_order() {
        let mut jobs = [19, 7, 12].map(|pid| Process {
            pid,
            start_ticks: Some(8),
            cpu_percent: Some(50.),
            ..Default::default()
        });
        let mut table = Table::default();
        table.sort_by(Column::Cpu);
        table.toggle(jobs[0].identity());
        let order = |jobs: &[Process]| {
            table
                .rows(&super::Snapshot {
                    processes: Some(jobs.to_vec()),
                    ..Default::default()
                })
                .into_iter()
                .map(|(p, open, _)| (p.pid, open))
                .collect::<Vec<_>>()
        };
        assert_eq!(order(&jobs), [(7, false), (12, false), (19, true)]);
        jobs.reverse();
        jobs[2].cpu_percent = Some(90.);
        assert_eq!(order(&jobs), [(19, true), (7, false), (12, false)]);
        jobs[2].start_ticks = Some(205);
        assert_eq!(order(&jobs)[0], (19, false));
    }
}
