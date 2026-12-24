use crate::{
    model::Snapshot,
    settings::{Layout, Section},
};

/// What the search field asks for. Everything that depends on whether hosts are
/// filtered asks here, because a search of only spaces filters nothing.
pub(super) struct Filter(String);

impl Filter {
    pub(super) fn new(search: &str) -> Self {
        Self(search.trim().to_lowercase())
    }

    pub(super) fn active(&self) -> bool {
        !self.0.is_empty()
    }

    fn matches(&self, host: &Snapshot, layout: &Layout) -> bool {
        let contains = |value: &str| value.to_lowercase().contains(&self.0);
        contains(&host.alias)
            || contains(layout.display_name(&host.alias))
            || host.processes.iter().flatten().any(|job| {
                job.user.as_deref().is_some_and(contains)
                    || job.command_text().is_some_and(contains)
            })
            || host.gpus.iter().any(|gpu| {
                contains(&gpu.model)
                    || contains(&gpu.id.vendor.device_label(&gpu.index))
                    || gpu.allocations.iter().any(|a| contains(&a.user))
            })
            || (self.0 == "you" && host.gpus_used_by_login() > 0)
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
