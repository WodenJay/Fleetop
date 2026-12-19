use crate::model::Snapshot;
use gpui_kit::{Bounds, Pixels, Point, Size, WindowBounds};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
};

#[test]
fn theme_menu_starts_with_fleetop_then_sorts_by_name() {
    let names = Appearance::ALL.map(Appearance::name);
    assert_eq!(names.len(), 15);
    assert_eq!(&names[..2], &["Fleetop Dark", "Fleetop Light"]);
    assert!(names[2..].windows(2).all(|pair| pair[0] < pair[1]));
}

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

impl Appearance {
    pub const ALL: [Self; 15] = [
        Self::FleetopDark,
        Self::FleetopLight,
        Self::CatppuccinLatte,
        Self::CatppuccinMocha,
        Self::Dracula,
        Self::GitHubDark,
        Self::GitHubLight,
        Self::GruvboxDark,
        Self::Nord,
        Self::OneDark,
        Self::SolarizedDark,
        Self::SolarizedLight,
        Self::TokyoNight,
        Self::VsCodeDarkModern,
        Self::VsCodeLightModern,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::FleetopDark => "Fleetop Dark",
            Self::FleetopLight => "Fleetop Light",
            Self::CatppuccinLatte => "Catppuccin Latte",
            Self::CatppuccinMocha => "Catppuccin Mocha",
            Self::Dracula => "Dracula",
            Self::GitHubDark => "GitHub Dark",
            Self::GitHubLight => "GitHub Light",
            Self::GruvboxDark => "Gruvbox Dark",
            Self::Nord => "Nord",
            Self::OneDark => "One Dark",
            Self::SolarizedDark => "Solarized Dark",
            Self::SolarizedLight => "Solarized Light",
            Self::TokyoNight => "Tokyo Night",
            Self::VsCodeDarkModern => "VS Code Dark Modern",
            Self::VsCodeLightModern => "VS Code Light Modern",
        }
    }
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
    pub scale: Scale,
    pub mode: Mode,
    window_sizes: HashMap<Mode, Size<Pixels>>,
    window_origin: Option<Point<Pixels>>,
    pub tile: bool,
    pub tile_bounds: Option<gpui_kit::Bounds<Pixels>>,
    tile_shrink: Option<Pixels>,
    pub terminal: Terminal,
    groups: Vec<Group>,
    pins: Vec<String>,
    names: HashMap<String, String>,
    notes: HashMap<String, Note>,
    collapsed: HashSet<String>,
    pub hidden: HashSet<String>,
}

#[derive(Serialize, Deserialize)]
struct Group {
    name: String,
    aliases: Vec<String>,
}

impl Layout {
    pub fn open(path: Option<PathBuf>) -> Self {
        let error = match path {
            Some(path) => match Self::load(&path) {
                Ok(mut layout) => {
                    layout.path = Some(path);
                    return layout;
                }
                Err(e) => format!("Cannot load layout: {e}"),
            },
            None => "No settings directory".into(),
        };
        // Keep edits in memory without overwriting a file we couldn't read.
        Self {
            error: Some(error),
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

    pub fn toggle_tile(&mut self, height: Pixels, chrome: Pixels, minimum: Pixels) -> Pixels {
        self.tile = !self.tile;
        if self.tile {
            let target = (height - chrome).max(minimum);
            self.tile_shrink = Some(height - target);
            target
        } else {
            height + self.tile_shrink.take().unwrap_or(chrome)
        }
    }

    pub fn window_size(&self) -> Option<Size<Pixels>> {
        self.window_sizes.get(&self.mode).copied()
    }

    pub fn remember_windowed_size(&mut self, bounds: WindowBounds) -> bool {
        let WindowBounds::Windowed(bounds) = bounds else {
            return false;
        };
        if self.tile {
            self.tile_bounds = Some(bounds);
        } else {
            self.window_sizes.insert(self.mode, bounds.size);
            self.window_origin = Some(bounds.origin);
        }
        true
    }

    /// Saved bounds to reopen at and the display that holds them, or `None` to center the window.
    /// Windows reads window bounds in the given display's own logical pixels.
    pub fn launch_bounds<D: Copy>(
        &self,
        displays: &[(D, Bounds<Pixels>)],
    ) -> Option<(D, Bounds<Pixels>)> {
        let bounds = if self.tile {
            self.tile_bounds?
        } else {
            Bounds::new(self.window_origin?, self.window_size()?)
        };
        // A display may have been unplugged since the last run.
        displays
            .iter()
            .find(|(_, area)| area.contains(&bounds.origin))
            .map(|&(id, _)| (id, bounds))
    }

    pub fn switch_mode(&mut self, mode: Mode, bounds: WindowBounds) -> Option<Size<Pixels>> {
        let windowed = self.remember_windowed_size(bounds);
        self.mode = mode;
        if windowed { self.window_size() } else { None }
    }

    pub fn save(&mut self) {
        if let Some(path) = &self.path {
            self.error = self
                .write(path)
                .err()
                .map(|e| format!("Cannot save layout: {e}"));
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
    fn switching_modes_only_records_and_restores_normal_windows() {
        use gpui_kit::{Bounds, WindowBounds::*, point, px, size};
        let mut layout = Layout::default();
        let cards = Bounds::new(point(px(50.), px(80.)), size(px(900.), px(700.)));
        let big = Bounds::new(point(px(0.), px(0.)), size(px(1920.), px(1080.)));
        assert_eq!(layout.switch_mode(Mode::Overview, Windowed(cards)), None);
        assert_eq!(layout.switch_mode(Mode::Cards, Maximized(big)), None);
        assert_eq!(layout.mode, Mode::Cards);
        assert_eq!(layout.switch_mode(Mode::Overview, Fullscreen(big)), None);
        assert_eq!(layout.window_size(), None);
        assert_eq!(
            layout.switch_mode(Mode::Cards, Windowed(big)),
            Some(cards.size)
        );
    }

    #[test]
    fn normal_window_reopens_where_it_was_left_while_its_display_exists() {
        use gpui_kit::{Bounds, point, px, size};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layout.json");
        let mut layout = Layout::open(Some(path.clone()));
        let left = Bounds::new(point(px(-1500.), px(200.)), size(px(900.), px(700.)));
        layout.remember_windowed_size(WindowBounds::Windowed(left));
        layout.save();
        let layout = Layout::open(Some(path));
        let primary = Bounds::new(point(px(0.), px(0.)), size(px(1920.), px(1080.)));
        let second = Bounds::new(point(px(-1920.), px(0.)), size(px(1920.), px(1080.)));
        assert_eq!(
            layout.launch_bounds(&[(1, primary), (2, second)]),
            Some((2, left))
        );
        assert_eq!(layout.launch_bounds(&[(1, primary)]), None);
    }

    #[test]
    fn tile_reverses_only_the_height_it_could_remove() {
        use gpui_kit::px;
        let mut layout = Layout::default();
        assert_eq!(layout.toggle_tile(px(350.), px(120.), px(320.)), px(320.));
        assert_eq!(layout.toggle_tile(px(400.), px(120.), px(320.)), px(430.));
    }

    #[test]
    fn tile_restores_position_and_size_without_overwriting_normal_size() {
        use gpui_kit::{Bounds, point, px, size};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layout.json");
        let mut layout = Layout::open(Some(path.clone()));
        let normal = size(px(940.), px(730.));
        layout.remember_windowed_size(WindowBounds::Windowed(Bounds::new(
            Default::default(),
            normal,
        )));
        layout.tile = true;
        let tile = Bounds::new(point(px(-920.), px(60.)), size(px(800.), px(422.)));
        layout.remember_windowed_size(WindowBounds::Windowed(tile));
        layout.save();
        let layout = Layout::open(Some(path));
        assert!(layout.tile);
        assert_eq!(layout.tile_bounds, Some(tile));
        assert_eq!(layout.window_size(), Some(normal));
    }

    #[test]
    fn older_layouts_remember_each_modes_window_size_independently() {
        use gpui_kit::{Bounds, px, size};
        let normal = |size| WindowBounds::Windowed(Bounds::new(Default::default(), size));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layout.json");
        fs::write(&path, r#"{"mode":"overview"}"#).unwrap();
        let mut layout = Layout::open(Some(path.clone()));
        assert_eq!(layout.window_size(), None);
        layout.remember_windowed_size(normal(size(px(640.5), px(480.))));
        layout.mode = Mode::Cards;
        assert_eq!(layout.window_size(), None);
        layout.remember_windowed_size(normal(size(px(900.), px(700.))));
        layout.save();
        let mut layout = Layout::open(Some(path));
        assert_eq!(layout.window_size(), Some(size(px(900.), px(700.))));
        layout.mode = Mode::Overview;
        assert_eq!(layout.window_size(), Some(size(px(640.5), px(480.))));
    }

    #[test]
    fn edits_never_overwrite_an_unreadable_layout() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layout.json");
        fs::write(&path, b"{broken").unwrap();
        let mut layout = Layout::open(Some(path.clone()));
        let error = layout.error.clone().unwrap();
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
        assert!(layout.error.is_some());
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
