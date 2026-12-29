use super::super::ps;
use fleetop_core::{
    daemon::{Jobs, StatusOptions},
    filter::Filter,
    model::Occupancy,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum View {
    #[default]
    Status,
    Inspect,
    Devices,
    Free,
    Ps,
}

impl View {
    pub const ALL: [Self; 5] = [
        Self::Status,
        Self::Inspect,
        Self::Devices,
        Self::Free,
        Self::Ps,
    ];

    fn device_rows(self) -> bool {
        matches!(self, Self::Devices | Self::Free)
    }

    fn free_only(self) -> bool {
        self == Self::Free
    }

    fn cpu_status(self, cpu: bool) -> bool {
        self == Self::Status && cpu
    }

    pub(super) fn filter_hint(self, cpu: bool) -> String {
        let mut hint = String::from("Alias or --group NAME · --pinned · --search TEXT");
        if self.cpu_status(cpu) || self == Self::Inspect {
            return hint;
        }
        hint.push_str(" · --vendor NAME");
        if !self.free_only() {
            hint.push_str("\n--mine or --user NAME");
        }
        if self.device_rows() {
            hint.push_str("\n--model NAME");
            if self.free_only() {
                hint.push_str(" · --min-count N · --min-memory 16GiB");
            } else {
                hint.push_str(" · --state free|taken|unknown");
            }
        }
        if self == Self::Ps {
            hint.push_str("\n--all or --ignored · --sort FIELD · --full-command reveals arguments");
        }
        hint
    }

    // Use defaults for a query, but keep suspended conditions across edits.
    fn inherit_inactive(self, filter: &mut Filter, from: &Filter) {
        if self.free_only() {
            filter.mine = from.mine;
            filter.user.clone_from(&from.user);
        } else {
            filter.min_count = from.min_count;
            filter.min_memory_mib = from.min_memory_mib;
        }
        if self != Self::Devices {
            filter.state = from.state;
        }
        if !self.device_rows() {
            filter.model.clone_from(&from.model);
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::Inspect => "inspect",
            Self::Devices => "devices",
            Self::Free => "free",
            Self::Ps => "ps",
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Filters {
    pub aliases: Vec<String>,
    pub options: StatusOptions,
    pub sort: Option<String>,
}

impl super::App {
    pub(super) fn toggle_resource(&mut self) {
        self.cpu = !self.cpu;
        if self.view == View::Status
            && (self.filters.device_constraints() || self.filters.options.filter.search.is_some())
        {
            self.replace_list();
        }
    }

    pub(super) fn active_filters(&self, view: View) -> Filters {
        let mut active = self.filters.clone();
        if view.cpu_status(self.cpu) {
            active.options.cpu_search = active.options.filter.search.take();
            active.options.filter = Default::default();
        }
        if view == View::Inspect {
            active.aliases = self.selected.iter().map(|k| k.alias.clone()).collect();
            if !self.monitoring.gpu() {
                active.options.jobs = Jobs::None;
            }
        }
        active
    }

    pub(super) fn edited_filters(&self, text: &str) -> Result<Filters, String> {
        let mut filters = self.filters.clone();
        filters.edit(self.view, text)?;
        if filters.sort.as_deref() == Some("cpu") {
            self.monitoring.require_cpu().map_err(|e| e.to_string())?;
        }
        if filters.device_constraints() && self.view == View::Status {
            self.monitoring.require_gpu().map_err(|e| e.to_string())?;
        }
        if self.view.cpu_status(self.cpu) {
            filters.restore_device_constraints(&self.filters)?;
        }
        Ok(filters)
    }
}

impl Filters {
    pub fn select_group(&mut self, name: &str) {
        self.aliases.clear();
        let pinned = self.options.scope.pinned;
        self.options.scope = Default::default();
        self.options.scope.pinned = pinned;
        if !name.is_empty() {
            self.options.scope.groups.push(name.to_owned());
        }
    }

    pub fn select_rules(&mut self) {
        self.options.jobs = Jobs::Rules {
            full_command: false,
        };
        self.sort = None;
    }

    fn device_constraints(&self) -> bool {
        let f = &self.options.filter;
        f.mine || f.user.is_some() || f.vendor.is_some()
    }

    fn restore_device_constraints(&mut self, previous: &Self) -> Result<(), String> {
        if self.device_constraints() {
            return Err("Switch to GPU to filter by device or user.".into());
        }
        let search = self.options.filter.search.take();
        self.options.filter = previous.options.filter.clone();
        self.options.filter.search = search;
        Ok(())
    }

    pub fn query(&self, view: View) -> StatusOptions {
        let mut q = self.options.clone();
        q.watch = true;
        q.cpu = matches!(view, View::Status | View::Inspect);
        q.inspect = view == View::Inspect;
        q.history = q.inspect;
        q.device_rows = view.device_rows();
        q.free_only = view.free_only();
        view.inherit_inactive(&mut q.filter, &Filter::default());
        if q.inspect {
            q.scope = Default::default();
            q.filter = Default::default();
        }
        q.jobs = match (view, q.jobs) {
            (View::Ps, jobs @ (Jobs::Rules { .. } | Jobs::List { .. })) => jobs,
            (View::Ps | View::Inspect, jobs) => Jobs::List {
                all: false,
                full_command: matches!(
                    jobs,
                    Jobs::Rules { full_command: true }
                        | Jobs::List {
                            full_command: true,
                            ..
                        }
                ),
            },
            _ => Jobs::None,
        };
        q
    }

    pub fn edit(&mut self, view: View, text: &str) -> Result<(), String> {
        let mut args = shlex::split(text)
            .ok_or("Unclosed quote")?
            .into_iter()
            .peekable();
        let mut q = StatusOptions::default();
        let mut aliases = vec![];
        let mut flags = ps::Flags::default();
        let mut errors = vec![];
        while let Some(arg) = args.next() {
            if !arg.starts_with('-') {
                aliases.push(arg);
            } else if !(view == View::Ps && flags.flag(&arg, &mut args, &mut errors)
                || crate::filters::flag(
                    view.name(),
                    &arg,
                    &mut args,
                    &mut q.scope,
                    &mut q.filter,
                    &mut errors,
                ))
            {
                return Err(format!("Unknown option: {arg}"));
            }
        }
        if !aliases.is_empty() && !q.scope.groups.is_empty() {
            return Err("Choose aliases or --group".into());
        }
        if q.filter.mine && q.filter.user.is_some() {
            return Err("Choose --mine or --user".into());
        }
        q.jobs = flags.jobs(&mut errors);
        if let Some(e) = errors.into_iter().next() {
            return Err(e.message);
        }
        let old = &self.options;
        if view != View::Ps {
            q.jobs = old.jobs;
        } else {
            self.sort = flags.sort;
        }
        view.inherit_inactive(&mut q.filter, &old.filter);
        self.aliases = aliases;
        self.options = q;
        Ok(())
    }

    pub fn command(&self, view: View, flags: &str) -> String {
        let args = self.args(view);
        ["fleetop", view.name(), &args, flags, "--tui"]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn args(&self, view: View) -> String {
        let q = self.query(view);
        let mut args = self.aliases.clone();
        for group in q.scope.groups {
            args.extend(["--group".into(), group]);
        }
        if q.scope.pinned {
            args.push("--pinned".into());
        }
        let f = q.filter;
        if f.mine {
            args.push("--mine".into());
        }
        for (key, value) in [
            ("--search", q.cpu_search.or(f.search)),
            ("--user", f.user),
            ("--vendor", f.vendor.map(|v| v.label().to_lowercase())),
            ("--model", f.model),
            (
                "--state",
                f.state.map(|s| {
                    match s {
                        Occupancy::Free => "free",
                        Occupancy::Taken => "taken",
                        Occupancy::Unknown => "unknown",
                    }
                    .into()
                }),
            ),
            ("--min-count", f.min_count.map(|n| n.to_string())),
            ("--min-memory", f.min_memory_mib.map(|n| format!("{n}MiB"))),
        ] {
            if let Some(value) = value {
                args.extend([key.into(), value]);
            }
        }
        if let Jobs::List { all: true, .. } = q.jobs {
            args.push("--all".into());
        }
        if let Jobs::Rules { .. } = q.jobs {
            args.push("--ignored".into());
        }
        if matches!(
            q.jobs,
            Jobs::List {
                full_command: true,
                ..
            } | Jobs::Rules { full_command: true }
        ) {
            args.push("--full-command".into());
        }
        if view == View::Ps
            && let Some(s) = &self.sort
        {
            args.extend(["--sort".into(), s.clone()]);
        }
        shlex::try_join(args.iter().map(String::as_str)).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_shared_filters_preserves_inactive_view_conditions() {
        let mut filters = Filters::default();
        filters
            .edit(View::Free, "--group 'Lab 1' --model H100 --min-count 4")
            .unwrap();
        assert_eq!(filters.args(View::Ps), "--group 'Lab 1'");
        filters
            .edit(View::Ps, "--mine --ignored --search 'abc xyz'")
            .unwrap();
        let query = filters.query(View::Free);
        assert!(query.scope.groups.is_empty());
        assert!(!query.filter.mine);
        assert_eq!(query.filter.search.as_deref(), Some("abc xyz"));
        assert_eq!(query.filter.min_count.unwrap().get(), 4);
        assert_eq!(query.filter.model.as_deref(), Some("H100"));
        assert!(filters.edit(View::Free, "--min-count 0").is_err());
        assert_eq!(filters.query(View::Free).filter.min_count.unwrap().get(), 4);
        assert!(matches!(
            filters.query(View::Ps).jobs,
            Jobs::Rules {
                full_command: false
            }
        ));
    }
}
