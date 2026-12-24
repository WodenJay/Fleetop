use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
};

pub fn path() -> Option<PathBuf> {
    std::env::var_os("FLEETOP_HOME")
        .map(PathBuf::from)
        .or_else(dirs::config_dir)
        .map(|dir| dir.join("Fleetop/layout.json"))
}

fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound && !path.is_symlink() => Ok(None),
        Err(e) => Err(e),
    }
}

pub fn load<T: Default + DeserializeOwned>(path: &Path) -> io::Result<T> {
    Ok(SettingsFile::open(path)?.1)
}

pub struct SettingsFile {
    path: PathBuf,
    committed: Option<Vec<u8>>,
}

impl SettingsFile {
    pub fn open<T: Default + DeserializeOwned>(path: &Path) -> io::Result<(Self, T)> {
        let committed = read(path)?;
        let value = match &committed {
            None => T::default(),
            Some(bytes) if bytes.iter().find(|c| !c.is_ascii_whitespace()) == Some(&b'{') => {
                serde_json::from_slice(bytes)?
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "expected a settings object",
                ));
            }
        };
        Ok((
            Self {
                path: path.into(),
                committed,
            },
            value,
        ))
    }

    pub fn save(&mut self, settings: &impl Serialize) -> io::Result<()> {
        let dir = self.path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        fs::create_dir_all(dir)?;
        // Lock a stable sibling: the settings file is replaced on commit.
        let lock = fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.path.with_extension("lock"))?;
        lock.lock()?;
        if read(&self.path)? != self.committed {
            return Err(io::Error::other(
                "Settings changed on disk. Reload before saving.",
            ));
        }
        let bytes = serde_json::to_vec_pretty(settings)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        io::Write::write_all(&mut file, &bytes)?;
        file.persist(&self.path)?;
        self.committed = Some(bytes);
        Ok(())
    }
}

/// Edit an offline inventory in one transaction. Keep other clients' fields opaque.
pub fn edit(
    path: &Path,
    inventory: &[String],
    targets: &[String],
    mut change: impl FnMut(&mut Organization, &str) -> io::Result<()>,
) -> io::Result<()> {
    #[derive(Default, Deserialize, Serialize)]
    struct Document {
        #[serde(flatten)]
        organization: Organization,
        #[serde(flatten)]
        other: serde_json::Map<String, serde_json::Value>,
    }
    let unknown: Vec<_> = targets
        .iter()
        .filter(|a| !inventory.contains(a))
        .map(String::as_str)
        .collect();
    if !unknown.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Unknown SSH aliases: {}", unknown.join(", ")),
        ));
    }
    let (mut file, mut document) = SettingsFile::open::<Document>(path)?;
    for alias in targets {
        change(&mut document.organization, alias)?;
    }
    file.save(&document)
}

pub const PINNED: &str = "Pinned";
pub const UNREACHABLE: &str = "Unreachable";

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub text: String,
    pub updated: i64,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Group {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    name: String,
    aliases: Vec<String>,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Organization {
    groups: Vec<Group>,
    pub collapsed: HashSet<String>,
    pins: Vec<String>,
    names: HashMap<String, String>,
    notes: HashMap<String, Note>,
    pub hidden: HashSet<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct GroupScope {
    pub groups: Vec<String>,
    pub pinned: bool,
    #[serde(default)]
    ids: Vec<String>,
}

impl GroupScope {
    pub(crate) fn bind(&mut self, organization: &Organization) {
        self.ids = self
            .groups
            .iter()
            .map(|name| organization.group_id(name).to_owned())
            .collect();
    }

    pub fn matches(&self, organization: &Organization, alias: &str) -> bool {
        (!self.pinned || organization.pinned(alias))
            && (self.groups.is_empty() || {
                let original = organization.original_group(alias);
                if self.ids.is_empty() {
                    self.groups.iter().any(|group| group == original)
                } else {
                    let id = organization.group_id(original);
                    self.ids.iter().any(|group| group == id)
                }
            })
    }
}

impl Organization {
    // Groups saved before IDs existed keep their original name as their identity.
    fn group_id<'a>(&'a self, name: &'a str) -> &'a str {
        self.groups
            .iter()
            .find(|g| g.name == name)
            .and_then(|g| g.id.as_deref())
            .unwrap_or(name)
    }

    pub(crate) fn current_group<'a>(&'a self, previous: &Self, name: &str) -> Option<&'a str> {
        let id = previous.group_id(name);
        self.groups
            .iter()
            .find(|g| g.id.as_deref().unwrap_or(&g.name) == id)
            .map(|g| g.name.as_str())
    }

    pub fn original_group(&self, alias: &str) -> &str {
        self.groups
            .iter()
            .find(|g| g.aliases.iter().any(|a| a == alias))
            .map_or("Hosts", |g| &g.name)
    }

    pub fn register<'a>(&mut self, aliases: impl Iterator<Item = &'a str>) {
        let new: Vec<_> = aliases
            .filter(|alias| {
                !self
                    .groups
                    .iter()
                    .any(|g| g.aliases.iter().any(|a| a == alias))
            })
            .map(str::to_owned)
            .collect();
        if let Some(hosts) = self.groups.iter_mut().find(|g| g.name == "Hosts") {
            hosts.aliases.extend(new);
        } else {
            // Don't shift existing sections when adding an empty default group.
            self.groups.insert(
                if new.is_empty() { self.groups.len() } else { 0 },
                Group {
                    id: None,
                    name: "Hosts".into(),
                    aliases: new,
                },
            );
        }
    }

    pub fn orders(&self) -> impl Iterator<Item = (&str, &[String])> {
        std::iter::once((PINNED, self.pins.as_slice())).chain(
            self.groups
                .iter()
                .map(|g| (g.name.as_str(), g.aliases.as_slice())),
        )
    }

    pub fn display_name<'a>(&'a self, alias: &'a str) -> &'a str {
        self.names.get(alias).map_or(alias, String::as_str)
    }

    pub fn note(&self, alias: &str) -> Option<&Note> {
        self.notes.get(alias)
    }

    pub fn note_changed(&self, alias: &str, text: &str) -> bool {
        match self.note(alias) {
            Some(note) => note.text != text,
            None => !text.trim().is_empty(),
        }
    }

    pub fn set_note(&mut self, alias: &str, text: &str, updated: i64) {
        if text.trim().is_empty() {
            self.notes.remove(alias);
        } else if self.note_changed(alias, text) {
            self.notes.insert(
                alias.into(),
                Note {
                    text: text.into(),
                    updated,
                },
            );
        }
    }

    pub fn rename(&mut self, alias: &str, name: &str) {
        let name = name.trim();
        if name.is_empty() || name == alias {
            self.names.remove(alias);
        } else {
            self.names.insert(alias.into(), name.into());
        }
    }

    pub fn pinned(&self, alias: &str) -> bool {
        self.pins.iter().any(|a| a == alias)
    }

    pub fn groups(&self) -> impl Iterator<Item = &str> {
        self.groups.iter().map(|g| g.name.as_str())
    }

    fn validate_name(&self, name: &str) -> Result<(), String> {
        if name.is_empty()
            || name.trim() != name
            || name.starts_with('-')
            || name.contains(char::is_control)
        {
            return Err("Use a nonempty group name without outer spaces, a leading dash or control characters.".into());
        }
        if ["Hosts", PINNED, UNREACHABLE]
            .iter()
            .any(|reserved| name.eq_ignore_ascii_case(reserved))
        {
            return Err(format!("Reserved group: {name}"));
        }
        if self
            .groups()
            .any(|existing| existing.to_lowercase() == name.to_lowercase())
        {
            return Err(format!("Group already exists: {name}"));
        }
        Ok(())
    }

    pub fn create_group(&mut self, name: &str) -> Result<(), String> {
        self.validate_name(name)?;
        // A recreated name must not pick up an old watch. Control characters
        // cannot occur in a group name, including the IDs of legacy groups.
        let id = u128::from_be_bytes(
            ring::rand::generate(&ring::rand::SystemRandom::new())
                .map_err(|_| "Cannot assign a group ID.")?
                .expose(),
        );
        self.groups.push(Group {
            id: Some(format!("\0{id}")),
            name: name.into(),
            aliases: vec![],
        });
        Ok(())
    }

    pub fn new_group_for(&mut self, alias: &str, name: &str) -> Result<(), String> {
        self.create_group(name)?;
        self.move_to_group(name, &[alias.into()])
    }

    fn editable_group(&self, name: &str) -> Result<usize, String> {
        if matches!(name, "Hosts" | PINNED | UNREACHABLE) {
            return Err(format!("Protected group: {name}"));
        }
        self.groups
            .iter()
            .position(|g| g.name == name)
            .ok_or_else(|| format!("Unknown group: {name}"))
    }

    pub fn rename_group(&mut self, old: &str, new: &str) -> Result<(), Vec<String>> {
        let index = self.editable_group(old);
        let valid = self.validate_name(new);
        let (Ok(index), Ok(())) = (&index, &valid) else {
            return Err(index.err().into_iter().chain(valid.err()).collect());
        };
        let group = &mut self.groups[*index];
        group.id.get_or_insert_with(|| old.into());
        group.name = new.into();
        if self.collapsed.remove(old) {
            self.collapsed.insert(new.into());
        }
        Ok(())
    }

    pub fn remove_group(&mut self, name: &str) -> Result<(), String> {
        let index = self.editable_group(name)?;
        let removed = self.groups.remove(index);
        self.collapsed.remove(name);
        self.register(removed.aliases.iter().map(String::as_str));
        Ok(())
    }

    pub fn move_to_group(&mut self, group: &str, aliases: &[String]) -> Result<(), String> {
        if matches!(group, PINNED | UNREACHABLE) || !self.groups().any(|g| g == group) {
            return Err(format!("Unknown or reserved group: {group}"));
        }
        for alias in aliases {
            if self.original_group(alias) != group {
                for g in &mut self.groups {
                    if g.name == group {
                        g.aliases.push(alias.clone());
                    } else {
                        g.aliases.retain(|a| a != alias);
                    }
                }
            }
        }
        Ok(())
    }

    pub fn unpin(&mut self, alias: &str) {
        self.pins.retain(|a| a != alias);
    }

    /// Insert before the next visible card in the drag preview.
    // `place` takes a slot in the original order, including hidden/offline aliases.
    pub fn place_before(&mut self, alias: &str, group: &str, before: Option<&str>) {
        if group != PINNED && !self.groups().any(|g| g == group) {
            return;
        }
        let order = if group == PINNED {
            Some(&self.pins)
        } else {
            self.groups
                .iter()
                .find(|g| g.name == group)
                .map(|g| &g.aliases)
        };
        let mut target = before;
        if let (Some(order), Some(next)) = (order, before)
            && let Some(i) = order.iter().position(|a| a == next)
            && order[..i].iter().any(|a| a == alias)
        {
            target = Some(&order[i - 1]);
        }
        if target == Some(alias) && group != PINNED && group != UNREACHABLE && !group.is_empty() {
            self.unpin(alias);
        } else {
            self.place(alias, group, target.map(str::to_owned).as_deref());
        }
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
                        id: None,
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
}
