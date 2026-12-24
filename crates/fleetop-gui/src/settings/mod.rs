mod ignored;
pub use ignored::IgnoreRule;
pub(crate) mod window;

use crate::model::Snapshot;
use gpui_kit::{Bounds, Pixels, Point, Size};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
};

pub const PINNED: &str = "Pinned";
pub const UNREACHABLE: &str = "Unreachable";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Appearance {
    FleetopLight,
    CatppuccinLatte,
    CatppuccinMocha,
    Dracula,
    GitHubDark,
    GitHubLight,
    GruvboxDark,
    Nord,
    OneDark,
    SolarizedDark,
    SolarizedLight,
    TokyoNight,
    VsCodeDarkModern,
    VsCodeLightModern,
    #[default]
    #[serde(other)]
    FleetopDark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AlertSound {
    Chime,
    Glass,
    #[default]
    #[serde(other)]
    Marimba,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CloseAction {
    Quit,
    #[default]
    #[serde(other)]
    Hide,
}

/// Who downloads and installs updates. Checking for them happens either way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateMode {
    Manual,
    #[default]
    #[serde(other)]
    Automatic,
}

/// What the show/hide shortcut does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShortcutMode {
    Hold,
    #[default]
    #[serde(other)]
    Toggle,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scale {
    #[default]
    Normal,
    Large,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Cards,
    Overview,
}

impl Scale {
    pub fn factor(self) -> f32 {
        match self {
            Self::Normal => 1.,
            Self::Large => 1.25,
        }
    }
}

/// How "Open terminal" starts ssh. The template survives switching back to Auto.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Terminal {
    pub custom: bool,
    pub template: String,
}

impl Terminal {
    pub fn active_template(&self) -> Option<&str> {
        self.custom.then_some(self.template.as_str())
    }
}

#[derive(Serialize, Deserialize)]
pub struct Note {
    pub text: String,
    pub updated: i64,
}

pub struct Section {
    pub name: String,
    pub collapsed: bool,
    pub hosts: Vec<Snapshot>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    #[serde(skip)]
    path: Option<PathBuf>,
    #[serde(skip)]
    pub error: Option<String>,
    pub theme: Appearance,
    pub alert_sound: AlertSound,
    pub close: CloseAction,
    pub paused_autostart: bool,
    pub updates: UpdateMode,
    pub window_hotkey: crate::hotkey::Binding,
    pub shortcut_mode: ShortcutMode,
    pub scale: Scale,
    pub mode: Mode,
    window_sizes: HashMap<Mode, Size<Pixels>>,
    window_origin: Option<Point<Pixels>>,
    pub tile: bool,
    tile_bounds: Option<Bounds<Pixels>>,
    tile_shrink: Option<Pixels>,
    pub terminal: Terminal,
    groups: Vec<Group>,
    pins: Vec<String>,
    names: HashMap<String, String>,
    notes: HashMap<String, Note>,
    collapsed: HashSet<String>,
    pub hidden: HashSet<String>,
    ignored: HashMap<String, Vec<IgnoreRule>>,
}

#[derive(Serialize, Deserialize)]
struct Group {
    name: String,
    aliases: Vec<String>,
}

impl Layout {
    pub fn open(path: Option<PathBuf>) -> Self {
        match path {
            Some(path) => match Self::load(&path) {
                Ok(mut layout) => {
                    layout.path = Some(path);
                    return layout;
                }
                Err(e) => eprintln!("Cannot load settings from {}: {e}", path.display()),
            },
            None => eprintln!("No settings directory"),
        };
        // Keep edits in memory without overwriting a file we couldn't read.
        Self {
            error: Some("Could not load settings. Changes won't be saved.".into()),
            ..Self::default()
        }
    }

    fn load(path: &Path) -> io::Result<Self> {
        match fs::read(path) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    pub fn save(&mut self) {
        if let Some(path) = &self.path {
            self.error = self.write(path).err().map(|e| {
                eprintln!("Cannot save settings to {}: {e}", path.display());
                "Could not save settings. Check folder permissions and free space.".into()
            });
        }
    }

    fn write(&self, path: &Path) -> io::Result<()> {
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

    /// Insert before the next visible card in the drag preview.
    // `place` takes a slot in the original order, including hidden/offline aliases.
    pub fn place_before(&mut self, alias: &str, group: &str, before: Option<&str>) {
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

    fn process_with_args(args: &str) -> crate::model::Process {
        let host = crate::monitor::sample_frame(
            format!(
                "@fleetop:gpu
0,A100,0,12,81920
@fleetop:gpu-status 0
@fleetop:process
gpu 0
job 0 42 12
ps 42 root 0 5
args 42 1 {args}
@fleetop:end
"
            )
            .as_bytes(),
        );
        host.processes.unwrap().pop().unwrap()
    }

    #[test]
    fn ambiguous_program_names_never_expose_arguments() {
        // Empty argv[0] followed by a secret; a rewritten title containing a path.
        for args in [
            "0073656372657400",
            "776f726b6572202d2d636f6e6669673d2f73656372657400",
        ] {
            assert!(IgnoreRule::from_process(&process_with_args(args)).is_none());
        }
    }

    #[test]
    fn ignored_commands_survive_reload_without_saving_arguments() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layout.json");
        let mut layout = Layout::open(Some(path.clone()));
        let job = &mut process_with_args("2f62696e2f586f72670073656372657400");
        let rule = IgnoreRule::from_process(job).unwrap();
        layout.set_ignored("lab", &rule, true);
        layout.save();
        assert!(!fs::read_to_string(&path).unwrap().contains("secret"));
        let mut layout = Layout::open(Some(path));
        assert!(layout.ignored("other").is_empty());
        let saved = &layout.ignored("lab")[0];
        assert_eq!(saved.program, "Xorg");
        job.pid = 101;
        assert!(saved.matches(job));
        assert!(!saved.matches(&process_with_args("2f62696e2f586f7267003a3000")));
        job.user = Some("alice".into());
        assert!(!saved.matches(job));
        layout.set_ignored("lab", &rule, false);
        assert!(layout.ignored("lab").is_empty());
    }

    #[test]
    fn blank_text_clears_a_note() {
        let mut layout = Layout::default();
        for blank in ["", " \n\t"] {
            layout.set_note("lab", "run", 1);
            layout.set_note("lab", blank, 2);
            assert!(layout.note("lab").is_none());
        }
    }

    #[test]
    fn note_timestamp_tracks_only_real_edits() {
        let mut layout = Layout::default();
        layout.set_note("lab", "run", 10);
        layout.set_note("lab", "run", 20);
        assert_eq!(layout.note("lab").unwrap().updated, 10);
        layout.set_note("lab", "done", 30);
        assert_eq!(layout.note("lab").unwrap().updated, 30);
    }

    #[test]
    fn multiline_note_survives_layout_reload_and_hiding() {
        let mut layout = Layout::default();
        layout.set_note("lab", "training\nGPU 2", 42);
        layout.hidden.insert("lab".into());
        let saved = serde_json::to_string(&layout).unwrap();
        let loaded: Layout = serde_json::from_str(&saved).unwrap();
        let note = loaded.note("lab").unwrap();
        assert_eq!(note.text, "training\nGPU 2");
        assert_eq!(note.updated, 42);
        assert!(loaded.note("other").is_none());
    }

    #[test]
    fn edits_never_overwrite_an_unreadable_layout() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layout.json");
        fs::write(&path, b"{broken").unwrap();
        let mut layout = Layout::open(Some(path.clone()));
        let error = layout.error.clone().unwrap();
        assert_eq!(error, "Could not load settings. Changes won't be saved.");
        layout.rename("lab", "Training");
        layout.save();
        assert_eq!(layout.display_name("lab"), "Training");
        assert_eq!(layout.error, Some(error));
        assert_eq!(fs::read(path).unwrap(), b"{broken");
    }

    #[test]
    fn save_retries_after_a_temporary_write_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layout.json");
        let mut layout = Layout::open(Some(path.clone()));
        fs::create_dir(&path).unwrap();
        layout.rename("lab", "Training");
        layout.save();
        assert_eq!(
            layout.error.as_deref(),
            Some("Could not save settings. Check folder permissions and free space.")
        );
        fs::remove_dir(&path).unwrap();
        layout.save();
        assert!(layout.error.is_none());
        let json: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert!(json.get("path").is_none() && json.get("error").is_none());
        assert_eq!(Layout::open(Some(path)).display_name("lab"), "Training");
    }

    #[test]
    fn alert_sound_defaults_and_round_trips() {
        for json in ["{}", r#"{"alert_sound":"future"}"#] {
            let mut layout: Layout = serde_json::from_str(json).unwrap();
            assert_eq!(layout.alert_sound, AlertSound::Marimba);
            layout.alert_sound = AlertSound::Glass;
            let saved = serde_json::to_string(&layout).unwrap();
            assert_eq!(
                serde_json::from_str::<Layout>(&saved).unwrap().alert_sound,
                AlertSound::Glass
            );
        }
    }

    #[test]
    fn updates_are_automatic_until_turned_off() {
        let mut layout: Layout = serde_json::from_str("{}").unwrap();
        assert_eq!(layout.updates, UpdateMode::Automatic);
        layout.updates = UpdateMode::Manual;
        let saved = serde_json::to_string(&layout).unwrap();
        let loaded: Layout = serde_json::from_str(&saved).unwrap();
        assert_eq!(loaded.updates, UpdateMode::Manual);
    }

    #[test]
    fn closing_hides_to_tray_by_default_and_remembers_quit() {
        for json in ["{}", r#"{"close":"future"}"#] {
            let mut layout: Layout = serde_json::from_str(json).unwrap();
            assert_eq!(layout.close, CloseAction::Hide);
            layout.close = CloseAction::Quit;
            let saved = serde_json::to_string(&layout).unwrap();
            assert_eq!(
                serde_json::from_str::<Layout>(&saved).unwrap().close,
                CloseAction::Quit
            );
        }
    }

    #[test]
    fn window_hotkey_defaults_to_alt_f_and_remembers_disabling() {
        let layout: Layout = serde_json::from_str("{}").unwrap();
        assert_eq!(layout.window_hotkey.as_deref(), Some("Alt+F"));
        for hotkey in [None, Some("Ctrl+Shift+F5")] {
            let mut layout = Layout::default();
            *layout.window_hotkey = hotkey.map(Into::into);
            let saved = serde_json::to_string(&layout).unwrap();
            let loaded: Layout = serde_json::from_str(&saved).unwrap();
            assert_eq!(loaded.window_hotkey.as_deref(), hotkey);
        }
    }

    #[test]
    fn the_shortcut_toggles_by_default_and_remembers_hold_to_peek() {
        for json in ["{}", r#"{"shortcut_mode":"future"}"#] {
            let mut layout: Layout = serde_json::from_str(json).unwrap();
            assert_eq!(layout.shortcut_mode, ShortcutMode::Toggle);
            layout.shortcut_mode = ShortcutMode::Hold;
            let saved = serde_json::to_string(&layout).unwrap();
            let loaded: Layout = serde_json::from_str(&saved).unwrap();
            assert_eq!(loaded.shortcut_mode, ShortcutMode::Hold);
        }
    }

    #[test]
    fn unknown_theme_does_not_disable_other_preferences() {
        let layout: Layout =
            serde_json::from_str(r#"{"theme":"unknown","scale":"large"}"#).unwrap();
        assert_eq!(layout.theme, Appearance::FleetopDark);
        assert_eq!(layout.scale, Scale::Large);
    }

    #[test]
    fn older_layouts_default_to_dark_normal_and_remember_choices() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layout.json");
        fs::write(&path, "{}").unwrap();
        let mut layout = Layout::open(Some(path.clone()));
        assert_eq!(layout.theme, Appearance::FleetopDark);
        assert_eq!(layout.scale, Scale::Normal);
        assert_eq!(layout.mode, Mode::Cards);
        layout.mode = Mode::Overview;
        layout.theme = Appearance::Nord;
        layout.scale = Scale::Large;
        layout.save();
        let layout = Layout::open(Some(path));
        assert_eq!(layout.theme, Appearance::Nord);
        assert_eq!(layout.scale, Scale::Large);
        assert_eq!(layout.mode, Mode::Overview);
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
    fn preview_slot_survives_forward_moves_pinning_and_invalid_drops() {
        let mut layout = Layout::default();
        layout.regroup(hosts());
        layout.place_before("alpha", "Hosts", Some("gamma"));
        assert_eq!(layout.regroup(hosts())[1].hosts[1].alias, "alpha");
        layout.place_before("alpha", PINNED, None);
        layout.place_before("alpha", UNREACHABLE, None);
        assert_eq!(layout.regroup(hosts())[0].hosts[0].alias, "alpha");
        layout.place_before("alpha", "Hosts", Some("gamma"));
        assert!(!layout.pinned("alpha"));
        assert_eq!(layout.regroup(hosts())[1].hosts[1].alias, "alpha");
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
        offline[1].fail("offline".into());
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
        let mut layout = Layout::open(Some(path.clone()));
        layout.regroup(hosts());
        layout.rename("beta", "Team GPU");
        layout.place("alpha", "Team", None);
        layout.place("beta", "Team", Some("alpha"));
        layout.place("beta", PINNED, None);
        layout.save();

        let mut layout = Layout::open(Some(path));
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
