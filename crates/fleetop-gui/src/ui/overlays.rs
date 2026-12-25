use super::{detail::Detail, notes::Editor};

/// What is open on top of a host card. Each of them hangs from that card, so this
/// decides what happens to it once the card is gone.
#[derive(Default)]
pub(crate) struct Overlays {
    detail: Option<Detail>,
    /// Host whose `…` menu is open.
    menu: Option<String>,
    editor: Option<Editor>,
}

/// Whether a note editor still has a button to hang from. The detail covers the cards.
fn anchored(alias: &str, detail: Option<&str>, visible: impl Fn(&str) -> bool) -> bool {
    detail.map_or_else(|| visible(alias), |detail| detail == alias)
}

impl Overlays {
    pub(super) fn detail(&self) -> Option<&Detail> {
        self.detail.as_ref()
    }

    pub(super) fn detail_mut(&mut self) -> Option<&mut Detail> {
        self.detail.as_mut()
    }

    pub(super) fn set_detail(&mut self, detail: Option<Detail>) {
        self.detail = detail;
    }

    pub(super) fn set_menu(&mut self, alias: &str, open: bool) {
        if open {
            self.menu = Some(alias.to_owned());
        } else {
            self.menu.take_if(|menu| menu == alias);
        }
    }

    pub(super) fn edit(&mut self, editor: Editor) {
        self.editor = Some(editor);
    }

    pub(super) fn editor(&self) -> Option<&Editor> {
        self.editor.as_ref()
    }

    pub(super) fn take_editor(&mut self) -> Option<Editor> {
        self.editor.take()
    }

    pub(super) fn editing(&self) -> bool {
        self.editor.is_some()
    }

    /// The editor to mount on this note button. A host has one on its card and one in its detail.
    pub(super) fn editor_at(&self, alias: &str, in_detail: bool) -> Option<&Editor> {
        self.editor
            .as_ref()
            .filter(|editor| editor.alias == alias && in_detail == self.detail.is_some())
    }

    /// Whether a card's hover-only actions must stay, because something hangs from them.
    pub(super) fn holds_actions(&self, alias: &str) -> bool {
        self.menu.as_deref() == Some(alias)
            || self.editor.as_ref().is_some_and(|e| e.alias == alias)
    }

    /// The search or the mode changed, which rebuilds the cards.
    pub(crate) fn cards_rebuilt(&mut self) {
        self.detail = None;
        // An unmounted menu never reports closing.
        self.menu = None;
    }

    /// Drops what lost its card. Returns an editor that did, so that its draft can be
    /// saved. An open detail stays, because it covers the cards.
    pub(super) fn retain(&mut self, visible: impl Fn(&str) -> bool) -> Option<Editor> {
        self.detail
            .take_if(|detail| detail.closing && !visible(&detail.alias));
        self.menu.take_if(|menu| !visible(menu));
        let detail = self.detail.as_ref().map(|detail| detail.alias.as_str());
        self.editor
            .take_if(|editor| !anchored(&editor.alias, detail, &visible))
    }
}

#[cfg(test)]
mod tests {
    use super::{Overlays, anchored};

    #[test]
    fn an_editor_outlives_its_card_only_inside_the_detail() {
        let gone = |_: &str| false;
        assert!(!anchored("titan", None, gone));
        assert!(anchored("titan", Some("titan"), gone));
        assert!(anchored("titan", None, |alias| alias == "titan"));
    }

    #[test]
    fn a_menu_closes_with_its_own_card() {
        let mut overlays = Overlays::default();
        overlays.set_menu("titan", true);
        overlays.set_menu("lab", false);
        overlays.retain(|alias| alias == "titan");
        assert!(overlays.holds_actions("titan"));
        overlays.retain(|alias| alias == "lab");
        assert!(!overlays.holds_actions("titan"));
    }
}
