use super::{detail::Detail, notes::Editor};
use gpui_kit::{FocusHandle, Window};

/// What is open on top of a host card. Each of them hangs from that card, so this
/// decides what happens to it once the card is gone.
#[derive(Default)]
pub(crate) struct Overlays {
    detail: Option<Detail>,
    /// The detail of the main window while a peek shows its own.
    stashed: Option<Detail>,
    /// The last menu of a card. It has the focus while it is open.
    popup: Option<FocusHandle>,
    /// Host whose `…` menu is open.
    menu: Option<String>,
    editor: Option<Editor>,
}

/// Whether a note editor still has a button to hang from. The detail covers the cards.
fn anchored(alias: &str, detail: Option<&str>, visible: impl Fn(&str) -> bool) -> bool {
    detail.map_or_else(|| visible(alias), |detail| detail == alias)
}

impl Overlays {
    pub(crate) fn detail(&self) -> Option<&Detail> {
        self.detail.as_ref()
    }

    pub(super) fn detail_mut(&mut self) -> Option<&mut Detail> {
        self.detail.as_mut()
    }

    pub(super) fn set_detail(&mut self, detail: Option<Detail>) {
        self.detail = detail;
    }

    /// The detail to draw, which may be fading out as a peek opens.
    pub(super) fn page_mut(&mut self) -> Option<&mut Detail> {
        self.detail.as_mut().or(self.stashed.as_mut())
    }

    pub(super) fn page(&self) -> Option<&Detail> {
        self.detail.as_ref().or(self.stashed.as_ref())
    }

    /// A peek starts at the cards.
    pub(crate) fn stash(&mut self) {
        self.stashed = self.detail.take();
        self.menu = None;
    }

    /// Gives the main window its detail back, or the one open in the peek if that is to
    /// `carry` over. Returns whether it did.
    pub(crate) fn unstash(&mut self, carry: bool) -> bool {
        let stashed = self.stashed.take();
        self.menu = None;
        self.detail.take_if(|detail| !carry || detail.closing);
        let carried = self.detail.is_some();
        if !carried {
            self.detail = stashed;
        }
        carried
    }

    pub(super) fn popup_opened(&mut self, popup: FocusHandle) {
        self.popup = Some(popup);
    }

    /// Whether a menu or an editor is open, which may reach out of a peek.
    pub(super) fn hang(&self, window: &Window) -> bool {
        self.editing()
            || self
                .popup
                .as_ref()
                .is_some_and(|popup| popup.is_focused(window))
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
