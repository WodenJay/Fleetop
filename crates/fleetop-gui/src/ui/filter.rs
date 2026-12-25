use crate::{
    model::Snapshot,
    settings::{Layout, Section},
};

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct Criteria {
    pub scope: fleetop_core::settings::GroupScope,
    pub devices: fleetop_core::filter::Filter,
}

impl Criteria {
    pub(super) fn device_filter(&self) -> bool {
        let f = &self.devices;
        f.vendor.is_some() || f.model.is_some() || f.state.is_some() || f.mine || f.user.is_some()
    }

    pub(super) fn active(&self) -> bool {
        self.scope.pinned || !self.scope.groups.is_empty() || self.device_filter()
    }
}

#[derive(Default)]
pub(super) struct Filter {
    search: String,
    pub cpu: bool,
    pub criteria: Criteria,
}

impl Filter {
    pub(super) fn new(search: &str) -> Self {
        Self {
            search: search.trim().to_lowercase(),
            ..Default::default()
        }
    }

    pub(super) fn active(&self) -> bool {
        !self.search.is_empty() || self.criteria.active()
    }

    pub(super) fn totals<'a>(
        &self,
        hosts: impl Iterator<Item = &'a Snapshot>,
        layout: &Layout,
    ) -> crate::app::Totals {
        if !self.criteria.active() {
            return crate::app::totals(hosts);
        }
        fleetop_core::summary::filtered_totals(
            hosts.filter(|h| self.matches(h, layout)),
            &self.criteria.devices,
        )
    }

    pub(super) fn copy<'a>(
        &self,
        selected: impl Iterator<Item = &'a Snapshot>,
        layout: &Layout,
    ) -> Option<String> {
        if !self.criteria.active() {
            return fleetop_core::summary::available_gpus(selected);
        }
        fleetop_core::summary::filtered_available_gpus(
            selected.filter(|h| self.matches(h, layout)),
            &self.criteria.devices,
        )
    }

    fn matches(&self, host: &Snapshot, layout: &Layout) -> bool {
        if !self.criteria.scope.matches(layout, &host.alias) {
            return false;
        }
        if self.criteria.device_filter() {
            let rows = self
                .criteria
                .devices
                .on(host, layout.display_name(&host.alias));
            if !host.live() || !host.gpus.iter().any(|gpu| rows.device(gpu)) {
                return false;
            }
        }
        let contains = |value: &str| value.to_lowercase().contains(&self.search);
        if contains(&host.alias) || contains(layout.display_name(&host.alias)) {
            return true;
        }
        if self.cpu {
            return host.cpu.model.as_deref().is_some_and(contains)
                || host.cpu.processes.iter().flatten().any(|p| {
                    contains(&p.user)
                        || contains(&p.program)
                        || (self.search == "you" && p.user == host.ssh_user)
                });
        }
        host.processes.iter().flatten().any(|job| {
            job.user.as_deref().is_some_and(contains) || job.command_text().is_some_and(contains)
        }) || host.gpus.iter().any(|gpu| {
            contains(&gpu.model)
                || contains(&gpu.id.vendor.device_label(&gpu.index))
                || gpu.allocations.iter().any(|a| contains(&a.user))
        }) || (self.search == "you" && host.gpus_used_by_login() > 0)
    }

    /// Whether `section` is collapsed, and its matching hosts. A filter opens every section.
    pub(super) fn section<'a>(
        &self,
        section: &'a Section,
        layout: &Layout,
    ) -> (bool, Vec<&'a Snapshot>) {
        let hosts = section.hosts.iter();
        if self.active() {
            (false, hosts.filter(|h| self.matches(h, layout)).collect())
        } else {
            (section.collapsed, hosts.collect())
        }
    }

    /// Aliases of the cards the dashboard shows, in display order.
    pub(super) fn visible<'a>(&self, sections: &'a [Section], layout: &Layout) -> Vec<&'a str> {
        sections
            .iter()
            .flat_map(|section| {
                let (collapsed, hosts) = self.section(section, layout);
                if collapsed { vec![] } else { hosts }
            })
            .map(|host| host.alias.as_str())
            .collect()
    }

    pub(super) fn shows(&self, sections: &[Section], layout: &Layout, alias: &str) -> bool {
        self.visible(sections, layout).contains(&alias)
    }
}

#[cfg(test)]
mod tests {
    use super::Filter;
    use crate::{settings::Layout, test_support};

    #[test]
    fn personal_search_finds_a_shared_accelerator_without_memory_readings() {
        let mut host = crate::monitor::sample_frame(
            b"@fleetop:gpu
0,H100,0,0,81920
@fleetop:gpu-status 0
@fleetop:process
gpu 0
@fleetop:source amd
0,MI300X,0,-,-
@fleetop:gpu-status 0
@fleetop:process
job 0 1 -
job 0 2 -
ps 1 sam 1 1
ps 2 lee 1 1
@fleetop:end
",
        );
        let layout = Layout::default();
        let you = Filter::new("you");
        assert!(you.matches(&host, &layout));
        host.ssh_user = "visitor".into();
        assert!(!you.matches(&host, &layout));
        assert!(Filter::new("AMD 0").matches(&host, &layout));
    }

    #[test]
    fn structured_matches_narrow_whole_card_search_and_keep_shared_usage() {
        let mut host = crate::monitor::sample_frame(
            b"@fleetop:gpu
0,A100,0,0,81920
1,H100,10,300,81920
@fleetop:gpu-status 0
@fleetop:process
gpu 0
job 1 1 100
job 1 2 200
ps 1 sam 1 1
ps 2 lee 1 1
@fleetop:end
",
        );
        host.alias = "train".into();
        let mut layout = Layout::default();
        layout.place("train", "Lab", None);
        layout.place("train", crate::settings::PINNED, None);
        let mut filter = Filter::new("A100");
        filter.criteria.scope.groups.push("Lab".into());
        filter.criteria.scope.pinned = true;
        filter.criteria.devices.model = Some("h100".into());
        filter.criteria.devices.user = Some("lee".into());
        let counts = filter.totals([&host].into_iter(), &layout).nvidia();
        assert_eq!((counts.devices, counts.free, counts.mine), (1, 0, 1));
        filter.criteria.devices.user = Some("Lee".into());
        assert!(!filter.matches(&host, &layout));
        filter.criteria.devices.user = None;
        filter.criteria.devices.mine = true;
        assert!(filter.matches(&host, &layout));
        layout.unpin("train");
        assert!(!filter.matches(&host, &layout));
    }

    #[test]
    fn copy_keeps_whole_cards_until_structured_filters_apply() {
        let host = crate::monitor::sample_frame(
            b"@fleetop:gpu
0,A100,0,0,81920
1,H100,0,0,81920
@fleetop:gpu-status 0
@fleetop:process
gpu 0
gpu 1
@fleetop:source amd
0,MI250,0,0,81920
@fleetop:gpu-status 0
@fleetop:process
gpu 0
@fleetop:end
",
        );
        let layout = Layout::default();
        let mut filter = Filter::new("a100");
        let copy = |filter: &Filter| filter.copy([&host].into_iter(), &layout);
        assert_eq!(
            copy(&filter).as_deref(),
            Some("Available accelerators: train: NVIDIA 0, NVIDIA 1, AMD 0")
        );
        filter.criteria.devices.model = Some("H100".into());
        assert_eq!(
            copy(&filter).as_deref(),
            Some("Available accelerators: train: NVIDIA 1")
        );
        filter.search = "other".into();
        assert_eq!(copy(&filter), None);
    }

    #[test]
    fn only_spaces_filter_nothing() {
        let mut section = test_support::section();
        section.collapsed = true;
        let filter = Filter::new("  ");
        assert!(!filter.active());
        let (collapsed, hosts) = filter.section(&section, &Layout::default());
        assert!(collapsed);
        assert_eq!(hosts.len(), 2);
        assert!(Filter::new(" Titan ").active());
    }

    #[test]
    fn return_target_follows_recovery_and_live_search_results() {
        let mut layout = Layout::default();
        layout.toggle("Lab");
        layout.place("titan", "Lab", None);
        let mut host = test_support::section().hosts.pop().unwrap();
        host.fail("offline".into());
        let sections = layout.regroup(vec![host]);
        let (all, jobs) = (Filter::new(""), Filter::new("--output"));
        assert!(all.shows(&sections, &layout, "titan"));
        let mut sections = layout.regroup(test_support::section().hosts);
        assert!(!all.shows(&sections, &layout, "titan"));
        assert!(jobs.shows(&sections, &layout, "titan"));
        let lab = sections.iter_mut().find(|s| s.name == "Lab").unwrap();
        assert!(lab.collapsed);
        assert_eq!(lab.hosts[0].alias, "titan");
        lab.hosts[0].processes = None;
        assert!(!jobs.shows(&sections, &layout, "titan"));
    }

    #[test]
    fn search_follows_renames_without_regrouping() {
        let mut layout = Layout::default();
        let sections = layout.regroup(test_support::section().hosts);
        let matches = |layout: &Layout| Filter::new("studio").shows(&sections, layout, "titan");
        assert!(!matches(&layout));
        layout.rename("titan", "Studio");
        assert!(matches(&layout));
        layout.rename("titan", "");
        assert!(!matches(&layout));
    }

    #[test]
    fn filtering_reveals_jobs_without_changing_order_or_collapse() {
        let mut section = test_support::section();
        section.collapsed = true;
        let mut layout = Layout::default();
        layout.rename("titan", "Studio");
        for query in ["titan", "studio", "ehansen", "--output /home/ehansen"] {
            let (collapsed, hosts) = Filter::new(query).section(&section, &layout);
            assert!(!collapsed);
            assert_eq!(hosts.len(), 1);
            assert_eq!(hosts[0].alias, "titan");
        }
        for query in ["you", "lee", "a100"] {
            assert_eq!(Filter::new(query).section(&section, &layout).1.len(), 1);
        }
        section.hosts[1].ssh_user = "visitor".into();
        section.hosts[1].logged_in = Some(vec!["admin".into()]);
        let matches =
            |section: &_, query| !Filter::new(query).section(section, &layout).1.is_empty();
        for query in ["visitor", "admin"] {
            assert!(!matches(&section, query), "{query}");
        }
        section.hosts[1].processes = None;
        assert!(!matches(&section, "--output /home/ehansen"));
        let (collapsed, hosts) = Filter::new("").section(&section, &layout);
        assert!(collapsed);
        assert_eq!(hosts[0].alias, "lab-a100-01");
        assert_eq!(hosts[1].alias, "titan");
    }
}
