use super::{Pos, Reorder, Session};
use crate::{app::Fleetop, ui::detail::Origin};
use gpui_kit::{Bounds, ClickEvent, Context, Pixels, Window};
use std::time::Instant;

pub(in crate::ui::dashboard) enum CardTarget {
    Body(Origin),
    Checkbox,
}

#[derive(Debug, PartialEq)]
enum CardAction {
    Toggle,
    Extend,
    Detail(Origin),
}

impl Reorder {
    fn begin_press(&mut self, press: Option<Session>) {
        self.suppress_click = false;
        self.press = press;
    }

    pub(in crate::ui) fn cancel_pending_press(&mut self) {
        if !self.dragging() {
            self.end_press(false);
        }
    }

    pub(super) fn end_press(&mut self, commit: bool) -> Option<Session> {
        let press = self.press.take()?;
        // Mouse-up capture runs before GPUI dispatches the card click. Esc and
        // Peek dismissal can also end the press before the mouse goes up.
        self.suppress_click = !commit || press.active();
        press.active().then_some(press)
    }

    fn click(&self, target: CardTarget, secondary: bool, shift: bool) -> Option<CardAction> {
        match target {
            // The overhanging checkbox can be pressed without a body mouse-down.
            CardTarget::Checkbox => Some(CardAction::Toggle),
            CardTarget::Body(_) if self.suppress_click || self.dragging() => None,
            CardTarget::Body(_) if secondary => Some(CardAction::Toggle),
            CardTarget::Body(_) if shift => Some(CardAction::Extend),
            CardTarget::Body(origin) => Some(CardAction::Detail(origin)),
        }
    }
}

impl Fleetop {
    pub(in crate::ui::dashboard) fn press_card(
        &mut self,
        alias: &str,
        pointer: Pos,
        bounds: Bounds<Pixels>,
        draggable: bool,
        cx: &Context<Self>,
    ) {
        let press = (draggable && !self.filter(cx).active()).then(|| {
            let mut press = Session::new(alias, pointer, bounds, Instant::now());
            if self.selection.len() > 1 && self.selection.contains(alias) {
                press.carry(|a| self.selection.contains(a), self.sessions.sections());
            }
            press
        });
        self.motion.reorder.begin_press(press);
    }

    pub(in crate::ui::dashboard) fn click_card(
        &mut self,
        alias: &str,
        target: CardTarget,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.is_right_click() || event.is_middle_click() {
            return;
        }
        let mut modifiers = event.modifiers();
        if self.staged(window) {
            modifiers = crate::peek::without_shortcut(modifiers, self.hotkey.modifiers());
        }
        match self
            .motion
            .reorder
            .click(target, modifiers.secondary(cx), modifiers.shift)
        {
            Some(CardAction::Toggle) => self.toggle_selected(alias, cx),
            Some(CardAction::Extend) => self.extend_selection(alias, cx),
            Some(CardAction::Detail(origin)) => {
                self.open_detail(alias.to_owned(), origin, window, cx)
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{point, px};

    fn pressed() -> Reorder {
        Reorder {
            press: Some(Session::new(
                "lab",
                Pos::default(),
                Bounds::default(),
                Instant::now(),
            )),
            ..Default::default()
        }
    }

    fn body() -> CardTarget {
        CardTarget::Body(Origin::default())
    }

    #[test]
    fn release_below_threshold_dispatches_one_card_action() {
        let mut state = pressed();
        state.aim(point(px(3.), px(0.)), Pos::default());
        assert!(state.end_press(true).is_none());
        assert!(matches!(
            state.click(body(), false, false),
            Some(CardAction::Detail(_))
        ));
        assert_eq!(state.click(body(), false, true), Some(CardAction::Extend));
        assert_eq!(state.click(body(), true, true), Some(CardAction::Toggle));
    }

    #[test]
    fn escape_before_threshold_cancels_both_drag_and_click() {
        let mut state = pressed();
        state.cancel_pending_press();
        state.aim(point(px(10.), px(0.)), Pos::default());
        assert!(state.end_press(true).is_none());
        assert_eq!(state.click(body(), false, false), None);
        state.begin_press(None); // Filtered cards still open on click.
        assert!(matches!(
            state.click(body(), false, false),
            Some(CardAction::Detail(_))
        ));
    }

    #[test]
    fn drop_or_peek_dismissal_consumes_the_drag_but_not_the_next_checkbox() {
        for commit in [true, false] {
            let mut state = pressed();
            state.aim(point(px(10.), px(0.)), Pos::default());
            assert!(state.end_press(commit).is_some());
            assert!(!state.dragging());
            assert!(state.end_press(true).is_none());
            assert_eq!(state.click(body(), true, false), None);
            assert_eq!(
                state.click(CardTarget::Checkbox, false, false),
                Some(CardAction::Toggle)
            );
        }
    }
}
