use super::{
    Fleetop, Users,
    detail::Table,
    filter::Criteria,
    selection::Selection,
    settings::{SettingsDraft, SettingsPanel},
};
use crate::{app::window::Placement, settings::Draft};
use gpui_kit::{Context, Window, component::WindowExt};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Session {
    pub placement: Placement,
    dialog: Option<super::DialogDraft>,
    pub search: String,
    pub filters_open: bool,
    pub criteria: Criteria,
    settings: Option<SettingsDraft>,
    note: Option<Draft>,
    detail: Option<(String, Table)>,
    users: Users,
    selection: Selection,
}

fn path() -> std::path::PathBuf {
    crate::instance::directory().join("update-session.json")
}

pub(crate) enum Handoff {
    Blocked,
    RestartFailed,
    CleanupFailed(std::io::Error),
    Ready,
}

impl Session {
    pub(crate) fn restore(self, app: &mut Fleetop, window: &mut Window, cx: &mut Context<Fleetop>) {
        app.users = self.users;
        app.selection = self.selection;
        // Without a visible card an editor would auto-save on the first render.
        if let Some(note) = self.note {
            app.layout.pending_note = Some(note);
        }
        if let Some((alias, table)) = self.detail {
            app.show_detail(alias, Default::default(), table, window, cx);
        }
        if let Some(draft) = self.settings {
            app.settings = Some(SettingsPanel::open(app, Some(draft), window, cx));
        }
        if let Some(dialog) = self.dialog {
            dialog.restore(app, window, cx);
        }
    }

    fn save(&self, path: &Path) -> anyhow::Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
        serde_json::to_writer(&mut file, self)?;
        file.as_file().sync_all()?;
        file.persist_noclobber(path)?;
        Ok(())
    }

    fn handoff(
        path: &Path,
        draft: Option<&Self>,
        schedule: impl FnOnce() -> bool,
    ) -> anyhow::Result<Handoff> {
        if let Some(draft) = draft {
            draft.save(path)?;
        }
        if schedule() {
            return Ok(Handoff::Ready);
        }
        if draft.is_some()
            && let Err(error) = fs::remove_file(path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            return Ok(Handoff::CleanupFailed(error));
        }
        Ok(Handoff::RestartFailed)
    }

    fn read(path: &Path, pending_note: bool) -> anyhow::Result<Option<Self>> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let session: Self = serde_json::from_slice(&bytes)?;
        anyhow::ensure!(
            !pending_note || session.note.is_none(),
            "Resolve the pending note before restoring the update draft."
        );
        Ok(Some(session))
    }

    pub(crate) fn load(pending_note: bool) -> Option<Self> {
        Self::read(&path(), pending_note).unwrap_or_else(|e| {
            eprintln!("Cannot restore update session: {e}");
            None
        })
    }

    pub(crate) fn clear() {
        if let Err(error) = fs::remove_file(path()) {
            eprintln!("Cannot remove saved update session: {error}");
        }
    }
}

impl Fleetop {
    pub(crate) fn handoff_for_update(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        schedule: impl FnOnce() -> bool,
    ) -> anyhow::Result<Handoff> {
        if self.layout.incompatible.is_some()
            && !self.sessions.connected()
            && self.layout.error.is_some()
        {
            // No session was loaded. Leave the original file for the new desktop.
            return Session::handoff(&path(), None, schedule);
        }
        let dialog = if self.layout.incompatible.is_some() {
            self.suspended_dialog.clone()
        } else if window.has_active_dialog(cx) {
            let Some(draft) = self.dialog_draft(cx) else {
                return Ok(Handoff::Blocked);
            };
            Some(draft)
        } else {
            None
        };
        self.layout.protect_draft()?;
        if self.layout.incompatible.is_none() {
            self.save_window_size(window);
            if let Some(error) = &self.layout.error {
                anyhow::bail!("{error}");
            }
        }
        let draft = Session {
            placement: Placement::capture(window, cx),
            dialog,
            search: self.search.read(cx).value().to_string(),
            filters_open: self.filters.open,
            criteria: self.filters.criteria.clone(),
            settings: self.settings.as_ref().map(|panel| panel.draft(cx)),
            note: self.overlays.editor().map(|editor| editor.draft(cx)),
            detail: self
                .overlays
                .detail()
                .filter(|detail| !detail.closing)
                .map(|detail| (detail.alias.clone(), detail.table.clone())),
            users: self.users.clone(),
            selection: self.selection.clone(),
        };
        Session::handoff(&path(), Some(&draft), schedule)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (crate::support::Home, std::path::PathBuf) {
        let home = crate::support::Home::new();
        let path = home.path().join("update-session.json");
        (home, path)
    }

    #[test]
    fn failed_restart_only_discards_the_new_draft() {
        let (_home, path) = fixture();
        let draft = Session::default();
        draft.save(&path).unwrap();
        let original = fs::read(&path).unwrap();
        assert!(matches!(
            Session::handoff(&path, None, || false),
            Ok(Handoff::RestartFailed)
        ));
        assert_eq!(fs::read(&path).unwrap(), original);

        fs::remove_file(&path).unwrap();
        assert!(matches!(
            Session::handoff(&path, Some(&draft), || false),
            Ok(Handoff::RestartFailed)
        ));
        assert!(matches!(
            Session::handoff(&path, Some(&draft), || true),
            Ok(Handoff::Ready)
        ));
        assert_eq!(fs::read(&path).unwrap(), original);
    }

    #[test]
    fn failed_restart_distinguishes_cleanup_from_save_failure() {
        let (_home, path) = fixture();
        let result = Session::handoff(&path, Some(&Session::default()), || {
            fs::remove_file(&path).unwrap();
            fs::create_dir(&path).unwrap();
            false
        });
        assert!(matches!(result, Ok(Handoff::CleanupFailed(_))));
    }

    #[test]
    fn update_remembers_the_open_detail_and_ignored_process_page() {
        let (_home, path) = fixture();
        let mut table = Table::default();
        table.ignored = true;
        Session {
            detail: Some(("lab".into(), table)),
            ..Default::default()
        }
        .save(&path)
        .unwrap();
        let (alias, table) = Session::read(&path, false)
            .unwrap()
            .unwrap()
            .detail
            .unwrap();
        assert_eq!(alias, "lab");
        assert!(table.ignored);
    }

    #[test]
    fn update_keeps_unsubmitted_edits_and_the_original_note() {
        let (_home, path) = fixture();
        Session {
            settings: Some(SettingsDraft {
                page: 2,
                template: "ssh {".into(),
            }),
            note: Some(Draft {
                alias: "lab".into(),
                text: "in progress\n".into(),
                original: Some(fleetop_core::settings::Note {
                    text: "before".into(),
                    updated: 42,
                }),
            }),
            ..Default::default()
        }
        .save(&path)
        .unwrap();
        assert!(Session::default().save(&path).is_err());
        assert!(Session::read(&path, true).is_err());
        let session = Session::read(&path, false).unwrap().unwrap();
        let settings = session.settings.unwrap();
        assert_eq!(settings.page, 2);
        assert_eq!(settings.template, "ssh {");
        let draft = session.note.unwrap();
        assert_eq!(draft.text, "in progress\n");
        assert_eq!(draft.original.unwrap().updated, 42);
    }

    #[test]
    fn update_restores_maximized_window_and_its_normal_bounds() {
        use gpui_kit::{Bounds, WindowBounds, point, px, size};
        let (_home, path) = fixture();
        let bounds = WindowBounds::Maximized(Bounds::new(
            point(px(-800.), px(50.)),
            size(px(700.), px(450.)),
        ));
        Session {
            placement: Placement {
                bounds,
                display: Some(42),
            },
            ..Default::default()
        }
        .save(&path)
        .unwrap();
        let restored = Session::read(&path, false).unwrap().unwrap();
        assert_eq!(restored.placement.bounds, bounds);
        assert_eq!(restored.placement.display, Some(42));
    }

    #[test]
    fn update_restores_search_and_filters() {
        let (_home, path) = fixture();
        let mut session = Session {
            search: "  lab  ".into(),
            ..Default::default()
        };
        session.criteria.scope.pinned = true;
        session.criteria.devices.model = Some("H100".into());
        session.save(&path).unwrap();
        let restored = Session::read(&path, false).unwrap().unwrap();
        assert_eq!(restored.search, "  lab  ");
        assert!(restored.criteria.scope.pinned);
        assert_eq!(restored.criteria.devices.model.as_deref(), Some("H100"));
    }
}
