use crate::model::Snapshot;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::Path,
};

pub const PINNED: &str = "Pinned";
pub const UNREACHABLE: &str = "Unreachable";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    Light,
    #[default]
    Dark,
    System,
}

pub struct Section {
    pub name: String,
    pub collapsed: bool,
    pub hosts: Vec<Snapshot>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    pub theme: Appearance,
    groups: Vec<Group>,
    pins: Vec<String>,
    names: HashMap<String, String>,
    collapsed: HashSet<String>,
    pub hidden: HashSet<String>,
}

#[derive(Serialize, Deserialize)]
struct Group {
    name: String,
    aliases: Vec<String>,
}

impl Layout {
    pub fn load(path: &Path) -> io::Result<Self> {
        match fs::read(path) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(&mut file, self)?;
        file.persist(path)?;
        Ok(())
    }

    pub fn display_name<'a>(&'a self, alias: &'a str) -> &'a str {
        self.names.get(alias).map_or(alias, String::as_str)
    }

    pub fn rename(&mut self, alias: &str, name: &str) {
        let name = name.trim();
        if name.is_empty() || name == alias {
            self.names.remove(alias);
        } else {
            self.names.insert(alias.into(), name.into());
        }
    }

    pub fn toggle(&mut self, group: &str) {
        if !self.collapsed.remove(group) {
            self.collapsed.insert(group.into());
        }
    }

    pub fn pinned(&self, alias: &str) -> bool {
        self.pins.iter().any(|a| a == alias)
    }

    pub fn groups(&self) -> impl Iterator<Item = &str> {
        self.groups.iter().map(|g| g.name.as_str())
    }

    pub fn unpin(&mut self, alias: &str) {
        self.pins.retain(|a| a != alias);
    }

    /// Drop onto a card's original slot, or append on a section header.
    pub fn place(&mut self, alias: &str, group: &str, target: Option<&str>) {
        if target == Some(alias) || group == UNREACHABLE || group.is_empty() {
            return;
        }
        let order = if group == PINNED {
            // Pins are a separate order: the original group keeps the host's slot.
            &mut self.pins
        } else {
            self.unpin(alias);
            for g in &mut self.groups {
                if g.name != group {
                    g.aliases.retain(|a| a != alias);
                }
            }
            let index = self
                .groups
                .iter()
                .position(|g| g.name == group)
                .unwrap_or_else(|| {
                    self.groups.push(Group {
                        name: group.into(),
                        aliases: Vec::new(),
                    });
                    self.groups.len() - 1
                });
            &mut self.groups[index].aliases
        };
        let slot = order.iter().position(|a| Some(a.as_str()) == target);
        order.retain(|a| a != alias);
        order.insert(slot.unwrap_or(order.len()), alias.into());
    }

    pub fn regroup(&mut self, hosts: Vec<Snapshot>) -> Vec<Section> {
        if self.groups.is_empty() {
            self.groups.push(Group {
                name: "Hosts".into(),
                aliases: vec![],
            });
        }
        let mut available = HashMap::new();
        let mut offline = vec![];
        for host in hosts {
            if !self.groups.iter().any(|g| g.aliases.contains(&host.alias)) {
                self.groups[0].aliases.push(host.alias.clone());
            }
            if host.failure.is_some() {
                offline.push(host);
            } else {
                available.insert(host.alias.clone(), host);
            }
        }
        let section = |name: &str, hosts| Section {
            name: name.into(),
            collapsed: self.collapsed.contains(name),
            hosts,
        };
        let mut take = |order: &[String]| {
            order
                .iter()
                .filter_map(|alias| available.remove(alias))
                .collect()
        };
        let mut sections = vec![section(PINNED, take(&self.pins))];
        for group in &self.groups {
            sections.push(section(&group.name, take(&group.aliases)));
        }
        if !offline.is_empty() {
            sections.push(section(UNREACHABLE, offline));
        }
        sections
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Snapshot;

    #[test]
    fn older_layouts_default_to_dark_and_remember_system_mode() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layout.json");
        fs::write(&path, "{}").unwrap();
        let mut layout = Layout::load(&path).unwrap();
        assert_eq!(layout.theme, Appearance::Dark);
        layout.theme = Appearance::System;
        layout.save(&path).unwrap();
        assert_eq!(Layout::load(&path).unwrap().theme, Appearance::System);
    }

    fn hosts() -> Vec<Snapshot> {
        ["alpha", "beta", "gamma"]
            .map(|alias| Snapshot {
                alias: alias.into(),
                ..Default::default()
            })
            .into()
    }

    #[test]
    fn dropping_on_a_card_moves_to_its_slot_in_either_direction() {
        let mut layout = Layout::default();
        layout.regroup(hosts());
        layout.place("alpha", "Hosts", Some("beta"));
        let sections = layout.regroup(hosts());
        assert_eq!(sections[1].hosts[1].alias, "alpha");
        layout.place("gamma", "Hosts", Some("beta"));
        let sections = layout.regroup(hosts());
        assert_eq!(sections[1].hosts[0].alias, "gamma");
    }

    #[test]
    fn outage_takes_precedence_without_changing_pin_order_or_collapse() {
        let mut layout = Layout::default();
        layout.regroup(hosts());
        layout.place("alpha", PINNED, None);
        layout.place("beta", PINNED, Some("alpha"));
        layout.toggle(PINNED);
        let mut offline = hosts();
        offline[1].failure = Some(crate::model::Failure::new("offline".into()));
        let sections = layout.regroup(offline);
        let last = sections.last().unwrap();
        assert_eq!(last.name, UNREACHABLE);
        assert_eq!(last.hosts[0].alias, "beta");
        assert_eq!(sections.iter().map(|s| s.hosts.len()).sum::<usize>(), 3);
        let recovered = layout.regroup(hosts());
        assert!(recovered[0].collapsed);
        assert_eq!(recovered[0].hosts[0].alias, "beta");
        assert_eq!(recovered[0].hosts[1].alias, "alpha");
    }

    #[test]
    fn restart_and_unpin_restore_group_order_and_alias() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layout.json");
        let mut layout = Layout::load(&path).unwrap();
        layout.regroup(hosts());
        layout.rename("beta", "Team GPU");
        layout.place("alpha", "Team", None);
        layout.place("beta", "Team", Some("alpha"));
        layout.place("beta", PINNED, None);
        layout.save(&path).unwrap();

        let mut layout = Layout::load(&path).unwrap();
        let sections = layout.regroup(hosts());
        assert_eq!(sections[0].name, PINNED);
        assert_eq!(sections[0].hosts[0].alias, "beta");
        assert_eq!(layout.display_name("beta"), "Team GPU");
        layout.unpin("beta");
        let sections = layout.regroup(hosts());
        let team = sections.iter().find(|s| s.name == "Team").unwrap();
        assert_eq!(
            team.hosts
                .iter()
                .map(|h| h.alias.as_str())
                .collect::<Vec<_>>(),
            ["beta", "alpha"]
        );
    }
}
