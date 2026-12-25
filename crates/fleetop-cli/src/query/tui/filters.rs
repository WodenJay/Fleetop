use super::super::ps;
use fleetop_core::{
    daemon::{Jobs, StatusOptions},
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
            self.revision += 1;
        }
    }

    pub(super) fn edited_filters(&self, text: &str) -> Result<Filters, String> {
        let mut filters = self.filters.clone();
        filters.edit(self.view, text)?;
        if self.cpu && self.view == View::Status {
            if filters.device_constraints() {
                return Err("Switch to GPU to filter by device or user.".into());
            }
            let search = filters.options.filter.search.take();
            filters.options.filter = self.filters.options.filter.clone();
            filters.options.filter.search = search;
        }
        Ok(filters)
    }
}

impl Filters {
    fn device_constraints(&self) -> bool {
        let f = &self.options.filter;
        f.mine || f.user.is_some() || f.vendor.is_some()
    }

    pub fn query(&self, view: View, cpu: bool) -> StatusOptions {
        let mut q = self.options.clone();
        if cpu && view == View::Status {
            q.cpu_search = q.filter.search.take();
            q.filter = Default::default();
        }
        q.watch = true;
        q.cpu = matches!(view, View::Status | View::Inspect);
        q.inspect = view == View::Inspect;
        q.history = q.inspect;
        q.device_rows = matches!(view, View::Devices | View::Free);
        q.free_only = view == View::Free;
        if !q.device_rows {
            q.filter.model = None;
        }
        if view != View::Devices {
            q.filter.state = None;
        }
        if q.free_only {
            q.filter.mine = false;
            q.filter.user = None;
        } else {
            q.filter.min_count = None;
            q.filter.min_memory_mib = None;
        }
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
        if view == View::Free {
            q.filter.mine = old.filter.mine;
            q.filter.user.clone_from(&old.filter.user);
        } else {
            q.filter.min_count = old.filter.min_count;
            q.filter.min_memory_mib = old.filter.min_memory_mib;
        }
        if view != View::Devices {
            q.filter.state = old.filter.state;
        }
        if !matches!(view, View::Devices | View::Free) {
            q.filter.model.clone_from(&old.filter.model);
        }
        self.aliases = aliases;
        self.options = q;
        Ok(())
    }

    pub fn command(&self, view: View, cpu: bool, flags: &str) -> String {
        let args = self.args(view, cpu);
        ["fleetop", view.name(), &args, flags, "--tui"]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn args(&self, view: View, cpu: bool) -> String {
        let q = self.query(view, cpu);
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
        assert_eq!(filters.args(View::Ps, false), "--group 'Lab 1'");
        filters
            .edit(View::Ps, "--mine --ignored --search 'abc xyz'")
            .unwrap();
        let query = filters.query(View::Free, false);
        assert!(query.scope.groups.is_empty());
        assert!(!query.filter.mine);
        assert_eq!(query.filter.search.as_deref(), Some("abc xyz"));
        assert_eq!(query.filter.min_count.unwrap().get(), 4);
        assert_eq!(query.filter.model.as_deref(), Some("H100"));
        assert!(filters.edit(View::Free, "--min-count 0").is_err());
        assert_eq!(
            filters
                .query(View::Free, false)
                .filter
                .min_count
                .unwrap()
                .get(),
            4
        );
        assert!(matches!(
            filters.query(View::Ps, false).jobs,
            Jobs::Rules {
                full_command: false
            }
        ));
    }
}
