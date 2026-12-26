mod ignored;
pub use ignored::IgnoreRule;
pub(crate) mod window;

use crate::model::Snapshot;
pub use fleetop_core::settings::{PINNED, UNREACHABLE};
use fleetop_core::{
    daemon::{Client, Settings},
    settings::{self, Organization},
};
use gpui_kit::{Bounds, Pixels, Point, Size};
use serde::{Deserialize, Serialize};
#[cfg(test)]
use std::fs;
use std::{collections::HashMap, path::PathBuf};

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

pub use fleetop_core::sounds::AlertSound;

pub use fleetop_core::daemon::update::UpdateMode;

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

pub struct Section {
    pub name: String,
    pub collapsed: bool,
    pub hosts: Vec<Snapshot>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    #[serde(skip)]
    file: Option<settings::SettingsFile>,
    #[serde(skip)]
    revision: Option<u64>,
    #[serde(skip)]
    remote: bool,
    #[serde(skip)]
    pub stopping: bool,
    #[serde(skip)]
    pub incompatible: Option<String>,
    #[serde(skip)]
    pub error: Option<String>,
    #[serde(skip)]
    pub pending_note: Option<Draft>,
    #[serde(skip)]
    draft_path: Option<PathBuf>,
    pub theme: Appearance,
    pub alert_sound: AlertSound,
    pub updates: UpdateMode,
    pub window_hotkey: crate::hotkey::Binding,
    pub shortcut_mode: ShortcutMode,
    pub scale: Scale,
    pub mode: Mode,
    pub cpu_view: bool,
    pub users_view: bool,
    window_sizes: HashMap<Mode, Size<Pixels>>,
    window_origin: Option<Point<Pixels>>,
    pub tile: bool,
    tile_bounds: Option<Bounds<Pixels>>,
    tile_shrink: Option<Pixels>,
    pub terminal: Terminal,
    #[serde(flatten)]
    pub shared: Settings,
}

#[derive(Serialize, Deserialize)]
pub struct Draft {
    pub alias: String,
    pub text: String,
    pub original: Option<settings::Note>,
}

impl std::ops::Deref for Layout {
    type Target = Organization;
    fn deref(&self) -> &Organization {
        &self.shared.organization
    }
}

impl std::ops::DerefMut for Layout {
    fn deref_mut(&mut self) -> &mut Organization {
        &mut self.shared.organization
    }
}

pub(crate) fn report(message: &str, error: std::io::Error) -> String {
    eprintln!("{message} {error}");
    message.to_owned()
}

fn save_error(error: std::io::Error) -> String {
    report(
        "Could not save settings. Check write access and try again.",
        error,
    )
}

impl Layout {
    pub fn cpu_view(&self) -> bool {
        use fleetop_core::daemon::Monitoring;
        match self.shared.monitoring() {
            Monitoring::Both => self.cpu_view,
            Monitoring::CpuOnly => true,
            Monitoring::GpuOnly => false,
        }
    }

    pub fn open(path: Option<PathBuf>) -> Self {
        match path {
            Some(path) => match settings::SettingsFile::open::<Self>(&path) {
                Ok((file, mut layout)) => {
                    let draft_path = path.with_file_name("note-draft.json");
                    match settings::load(&draft_path) {
                        Ok(draft) => layout.pending_note = draft,
                        Err(e) => {
                            layout.error = Some(report(
                                "Could not recover the note. Check note-draft.json and restart Fleetop.",
                                e,
                            ))
                        }
                    }
                    layout.draft_path = Some(draft_path);
                    layout.file = Some(file);
                    return layout;
                }
                Err(e) => eprintln!("Cannot load settings from {}: {e}", path.display()),
            },
            None => eprintln!("No settings directory"),
        };
        // Keep edits in memory without overwriting a file we couldn't read.
        Self {
            error: Some("Cannot load settings. Monitoring and saving are disabled. Repair layout.json and restart Fleetop.".into()),
            ..Self::default()
        }
    }

    pub fn attach(&mut self) -> bool {
        self.remote = self.file.take().is_some();
        self.remote
    }

    pub fn reset_revision(&mut self) {
        self.revision = None;
    }

    pub fn accept(&mut self, revision: u64, settings: Settings) -> bool {
        // The subscription can already have queued a frame when our write returns.
        if self.revision.is_some_and(|current| current > revision) {
            return false;
        }
        self.revision = Some(revision);
        self.shared = settings;
        true
    }

    pub fn save(&mut self) {
        self.persist(false);
    }

    fn persist(&mut self, shared: bool) {
        if self.incompatible.is_some() {
            return;
        }
        if !self.remote {
            let Some(mut file) = self.file.take() else {
                return;
            };
            self.error = file.save(self).err().map(save_error);
            self.file = Some(file);
            return;
        }
        let mut save = || -> std::io::Result<()> {
            if self.stopping && !shared {
                return Client::save_final_preferences(self);
            }
            let mut client = Client::connect()?
                .ok_or_else(|| std::io::Error::other("Fleetop is disconnected."))?;
            if shared {
                let revision = self
                    .revision
                    .ok_or_else(|| std::io::Error::other("Still connecting to Fleetop."))?;
                self.revision = Some(client.commit_layout(revision, self)?);
                Ok(())
            } else {
                client.save_preferences(self)
            }
        };
        self.error = save().err().map(|e| {
            report(
                "Could not save settings. Check that Fleetop is running and try again.",
                e,
            )
        });
    }

    pub fn commit(&mut self, edit: impl FnOnce(&mut Self)) {
        let previous = self.shared.clone();
        edit(self);
        self.persist(self.shared != previous);
        if self.error.is_some() {
            self.shared = previous;
        }
    }

    // A deliberate stop cannot wait for the editor to resolve a conflict.
    // Keep the draft outside the shared document, including its original note.
    pub fn protect_draft(&self) -> std::io::Result<()> {
        let Some(draft) = &self.pending_note else {
            return Ok(());
        };
        let path = self
            .draft_path
            .as_ref()
            .ok_or(std::io::ErrorKind::NotFound)?;
        let (mut file, _) = settings::SettingsFile::open::<Option<Draft>>(path)?;
        file.save(draft)
    }

    pub fn discard_draft(&mut self) {
        self.pending_note = None;
        if let Some(path) = &self.draft_path
            && let Err(e) = std::fs::remove_file(path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            self.error = Some(report(
                "Could not remove the draft. Check write access to note-draft.json.",
                e,
            ));
        }
    }

    pub fn commit_note(&mut self, draft: Draft, updated: i64) {
        let Draft {
            alias,
            text,
            original,
        } = &draft;
        if !self.note_changed(alias, text) {
            return;
        }
        if self.incompatible.is_some() {
            self.pending_note = Some(draft);
            return;
        }
        if self.stopping {
            // The dashboard revision expired with its owner. Compare against disk
            // under the same lock as other offline edits, never a stale layout.
            if Client::edit(|_, settings| {
                if settings.organization.note(alias) != original.as_ref() {
                    return Err(std::io::Error::other("Note changed."));
                }
                settings.organization.set_note(alias, text, updated);
                Ok(())
            })
            .is_ok()
            {
                return;
            }
        } else if self.note(alias) == original.as_ref() {
            self.commit(|layout| layout.set_note(alias, text, updated));
            if self.error.is_none() {
                return;
            }
        }
        self.pending_note = Some(draft);
    }

    pub fn toggle(&mut self, group: &str) {
        if !self.collapsed.remove(group) {
            self.collapsed.insert(group.into());
        }
    }

    pub fn regroup(&mut self, hosts: Vec<Snapshot>) -> Vec<Section> {
        self.register(hosts.iter().map(|host| host.alias.as_str()));
        let mut available = HashMap::new();
        let mut offline = vec![];
        for host in hosts {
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
        let mut sections: Vec<_> = self
            .orders()
            .map(|(name, aliases)| section(name, take(aliases)))
            .collect();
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
        let dir = crate::support::Home::new();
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
    fn incompatible_daemon_keeps_edits_local_until_desktop_reopens() {
        let dir = crate::support::Home::new();
        let path = dir.path().join("layout.json");
        let mut layout = Layout::open(Some(path.clone()));
        layout.incompatible = Some("2.0".into());
        layout.commit_note(
            Draft {
                alias: "train".into(),
                text: "mine".into(),
                original: None,
            },
            2,
        );
        layout.protect_draft().unwrap();
        layout.save();
        assert!(!path.exists());
        let restored = Layout::open(Some(path));
        assert_eq!(restored.pending_note.unwrap().text, "mine");
    }

    #[test]
    fn stop_preserves_a_conflict_until_the_editor_resolves_it() {
        let dir = crate::support::Home::new();
        let open = || Layout::open(Some(dir.path().join("layout.json")));
        let mut layout = open();
        layout.set_note("train", "external", 1);
        layout.save();
        layout.commit_note(
            Draft {
                alias: "train".into(),
                text: "mine".into(),
                original: None,
            },
            2,
        );
        layout.protect_draft().unwrap();
        let mut restored = open();
        assert_eq!(restored.note("train").unwrap().text, "external");
        assert_eq!(restored.pending_note.as_ref().unwrap().text, "mine");
        restored.discard_draft();
        assert!(open().pending_note.is_none());
    }

    #[test]
    fn single_resource_forces_the_view_without_overwriting_the_preference() {
        use fleetop_core::daemon::Monitoring;
        let mut layout = Layout::default();
        layout.shared.monitoring = Some(Monitoring::CpuOnly);
        assert!(layout.cpu_view());
        layout.shared.monitoring = Some(Monitoring::Both);
        assert!(!layout.cpu_view());
        layout.cpu_view = true;
        layout.shared.monitoring = Some(Monitoring::GpuOnly);
        assert!(!layout.cpu_view());
        layout.shared.monitoring = Some(Monitoring::Both);
        assert!(layout.cpu_view());
    }

    #[test]
    fn lazy_stream_edits_survive_reload_and_roll_back_on_conflict() {
        let dir = crate::support::Home::new();
        let path = dir.path().join("layout.json");
        fs::write(&path, "{}").unwrap();
        let mut layout = Layout::open(Some(path.clone()));
        assert!(layout.shared.lazy_stream());
        layout.commit(|layout| layout.shared.lazy_stream = Some(false));
        assert!(!Layout::open(Some(path.clone())).shared.lazy_stream());

        fs::write(path, "{}").unwrap();
        layout.commit(|layout| layout.shared.lazy_stream = Some(true));
        assert!(layout.error.is_some());
        assert!(!layout.shared.lazy_stream());
    }

    #[test]
    fn dashboard_updates_leave_local_preferences_and_drafts_alone() {
        let mut layout = Layout {
            mode: Mode::Overview,
            ..Default::default()
        };
        let draft = Draft {
            alias: "train".into(),
            text: "draft".into(),
            original: None,
        };
        let mut settings = fleetop_core::daemon::Settings::default();
        settings.organization.rename("train", "Training");
        settings.organization.set_note("train", "external", 1);
        assert!(layout.accept(2, settings));
        assert!(!layout.accept(1, Default::default()));
        assert_eq!(layout.mode, Mode::Overview);
        assert_eq!(layout.display_name("train"), "Training");
        assert_eq!(layout.note("train").unwrap().text, "external");
        layout.commit_note(draft, 3);
        assert_eq!(layout.pending_note.as_ref().unwrap().text, "draft");
        assert_eq!(layout.note("train").unwrap().text, "external");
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
        let dir = crate::support::Home::new();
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
    fn failed_unhide_keeps_the_committed_exclusion() {
        let dir = crate::support::Home::new();
        let path = dir.path().join("layout.json");
        fs::write(&path, r#"{"hidden":["private"]}"#).unwrap();
        let mut layout = Layout::open(Some(path.clone()));
        fs::write(&path, "{broken").unwrap();
        layout.commit(|draft| {
            draft.hidden.remove("private");
        });
        assert!(layout.error.is_some());
        assert!(layout.hidden.contains("private"));
        layout.commit_note(
            Draft {
                alias: "private".into(),
                text: "pending".into(),
                original: None,
            },
            100,
        );
        assert!(layout.note("private").is_none());
        assert_eq!(layout.pending_note.unwrap().text, "pending");
        assert_eq!(fs::read_to_string(&path).unwrap(), "{broken");
    }

    #[test]
    fn save_retries_after_a_temporary_write_error() {
        let dir = crate::support::Home::new();
        let path = dir.path().join("layout.json");
        let mut layout = Layout::open(Some(path.clone()));
        fs::create_dir(&path).unwrap();
        layout.rename("lab", "Training");
        layout.save();
        assert_eq!(
            layout.error.as_deref(),
            Some("Could not save settings. Check write access and try again.")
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
        let mut layout: Layout = serde_json::from_str("{}").unwrap();
        assert_eq!(layout.alert_sound, AlertSound::Marimba);
        layout.alert_sound = AlertSound::Glass;
        let saved = serde_json::to_string(&layout).unwrap();
        assert_eq!(
            serde_json::from_str::<Layout>(&saved).unwrap().alert_sound,
            AlertSound::Glass
        );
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
    fn a_new_session_restores_layout_without_a_close_policy() {
        let dir = crate::support::Home::new();
        let path = dir.path().join("layout.json");
        fs::write(&path, r#"{"close":"quit"}"#).unwrap();
        let mut layout = Layout::open(Some(path.clone()));
        assert_eq!(layout.theme, Appearance::FleetopDark);
        assert_eq!(layout.scale, Scale::Normal);
        assert_eq!(layout.mode, Mode::Cards);
        assert!(!layout.users_view);

        layout.theme = Appearance::Nord;
        layout.scale = Scale::Large;
        layout.mode = Mode::Overview;
        layout.users_view = true;
        layout.tile = true;
        layout.toggle("Training");
        layout.save();
        let saved: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert!(saved.get("close").is_none());
        let restored = Layout::open(Some(path));
        assert_eq!(restored.theme, Appearance::Nord);
        assert_eq!(restored.scale, Scale::Large);
        assert_eq!(restored.mode, Mode::Overview);
        assert!(restored.users_view && restored.tile);
        assert!(restored.collapsed.contains("Training"));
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
        let mut layout: Layout = serde_json::from_str("{}").unwrap();
        assert_eq!(layout.shortcut_mode, ShortcutMode::Toggle);
        layout.shortcut_mode = ShortcutMode::Hold;
        let saved = serde_json::to_string(&layout).unwrap();
        let loaded: Layout = serde_json::from_str(&saved).unwrap();
        assert_eq!(loaded.shortcut_mode, ShortcutMode::Hold);
    }

    #[test]
    fn unknown_choices_do_not_disable_other_preferences() {
        let layout: Layout = serde_json::from_str(
            r#"{"theme":"unknown","alert_sound":"future","shortcut_mode":"future","scale":"large"}"#,
        ).unwrap();
        assert_eq!(layout.theme, Appearance::FleetopDark);
        assert_eq!(layout.alert_sound, AlertSound::Marimba);
        assert_eq!(layout.shortcut_mode, ShortcutMode::Toggle);
        assert_eq!(layout.scale, Scale::Large);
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
    fn group_menu_edits_keep_pins_and_follow_collapsed_sections() {
        let mut layout = Layout::default();
        layout.regroup(hosts());
        layout.place("alpha", PINNED, None);
        layout.new_group_for("alpha", "Lab").unwrap();
        assert!(layout.new_group_for("beta", "Lab").is_err());
        assert_eq!(layout.original_group("beta"), "Hosts");
        layout.toggle("Lab");
        layout.rename_group("Lab", "Training").unwrap();
        let sections = layout.regroup(hosts());
        assert_eq!(sections[0].hosts[0].alias, "alpha");
        assert_eq!(sections[2].name, "Training");
        assert!(sections[2].collapsed);
        layout.remove_group("Training").unwrap();
        assert!(layout.pinned("alpha"));
        assert_eq!(layout.original_group("alpha"), "Hosts");
        assert!(!layout.collapsed.contains("Training"));
    }

    #[test]
    fn restart_and_unpin_restore_group_order_and_alias() {
        let dir = crate::support::Home::new();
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
