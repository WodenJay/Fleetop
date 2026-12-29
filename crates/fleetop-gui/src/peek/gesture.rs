use super::{jelly::Pose, spring::Spring};
use std::time::Duration;

/// Seconds.
const OPEN: f32 = 0.52;
const CLOSE: f32 = 0.18;
pub(super) const FLIGHT: f32 = 0.24;
const PAGES: f32 = 0.6 * FLIGHT;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Release {
    MainKey,
    Modifier,
    /// Close without allowing Keep peek (e.g. the shortcut was unregistered).
    Interrupted,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Press {
    Reveal,
    Continue,
    Keep,
    /// The main window was on its way back, and turns into a peek again.
    Return,
}

/// What an animation that reached its end leaves to do.
#[derive(Debug, PartialEq, Eq)]
pub enum Settled {
    /// The window is gone, so the stage must come down.
    Gone,
    /// The stage looks like the main window, which can now take its place.
    Kept,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Gone,
    /// Springing open, or resting open while the main key is held.
    Opening,
    /// Flying from the main window to the peek.
    Handoff,
    Closing,
    /// Flying from the peek to the main window.
    Keeping,
}

/// Turns holding the shortcut into the pose of the window.
#[derive(Default)]
pub struct Gesture {
    phase: Phase,
    /// Keep peek requires uninterrupted modifiers, even before the main key goes up.
    can_keep: bool,
    /// Where the current phase started, so that a change of direction never jumps.
    from: Pose,
    progress: f32,
    /// From the peek at 0 to the main window at 1.
    travel: Spring,
    /// Always heads away from the taskbar, even when Keep peek changes the destination.
    launch: Spring,
    /// How solid the pages of the main window are.
    pages: Spring,
}

impl Gesture {
    pub fn pose(&self) -> Pose {
        let mut pose = match self.phase {
            Phase::Gone => Pose::CLOSED,
            Phase::Opening => self.from.opening(self.progress),
            Phase::Handoff | Phase::Keeping => self.from.restoring(self.progress),
            Phase::Closing => self.from.closing(self.progress),
        };
        pose.travel = self.travel.at();
        pose.launch = self.launch.at();
        pose.pages = self.pages.at();
        pose
    }

    pub fn held(&self) -> bool {
        matches!(self.phase, Phase::Opening | Phase::Handoff)
    }

    /// The main window must keep its content until the first peek frame covers it.
    pub fn needs_tile(&self, awaiting_handoff: bool) -> bool {
        !awaiting_handoff && matches!(self.phase, Phase::Opening | Phase::Handoff | Phase::Closing)
    }

    pub fn gone(&self) -> bool {
        self.phase == Phase::Gone
    }

    /// Whether the animation has yet to reach its end.
    pub fn moving(&self) -> bool {
        match self.phase {
            Phase::Gone => false,
            // Nothing is left to see once the box is closed, wherever it was going.
            Phase::Closing => self.progress < 1.,
            _ => {
                self.progress < 1.
                    || self.travel.moving()
                    || self.launch.moving()
                    || self.pages.moving()
            }
        }
    }

    pub fn press(&mut self) -> Press {
        let keep = self.can_keep;
        if !self.held() {
            self.can_keep = true;
        }
        match self.phase {
            Phase::Gone => {
                self.start(Phase::Opening);
                Press::Reveal
            }
            Phase::Closing if keep && self.moving() => {
                self.start(Phase::Keeping);
                self.aim(1.);
                Press::Keep
            }
            Phase::Closing => {
                self.start(Phase::Opening);
                Press::Continue
            }
            Phase::Keeping => {
                self.start(Phase::Handoff);
                self.aim(0.);
                Press::Return
            }
            Phase::Opening | Phase::Handoff => Press::Continue,
        }
    }

    pub fn start_minimized(&mut self) {
        self.start(Phase::Handoff);
        self.from = Pose::OPEN;
        self.progress = 1.;
        self.launch = Spring::resting(1.);
        self.launch.aim(0.);
    }

    pub fn start_handoff(&mut self) {
        *self = Self {
            phase: Phase::Handoff,
            can_keep: self.can_keep,
            from: Pose::OPEN,
            progress: 1.,
            travel: Spring::resting(1.),
            launch: Spring::default(),
            pages: Spring::resting(1.),
        };
        self.aim(0.);
    }

    /// The main window comes back with a page that the peek already shows.
    pub fn carry_page(&mut self) {
        self.pages = Spring::resting(1.);
    }

    /// Returns true once, when the stage should stop taking pointer input.
    pub fn release(&mut self, reason: Release) -> bool {
        if reason != Release::MainKey {
            self.can_keep = false;
        }
        if reason == Release::Modifier || !self.held() {
            return false;
        }
        self.start(Phase::Closing);
        true
    }

    fn start(&mut self, phase: Phase) {
        self.from = self.pose();
        self.phase = phase;
        self.progress = 0.;
    }

    fn aim(&mut self, travel: f32) {
        self.travel.aim(travel);
        self.pages.aim(travel);
    }

    pub fn advance(&mut self, dt: Duration) {
        let duration = match self.phase {
            Phase::Gone => return,
            Phase::Opening => OPEN,
            Phase::Closing => CLOSE,
            Phase::Handoff | Phase::Keeping => FLIGHT,
        };
        let dt = dt.as_secs_f32();
        self.progress = (self.progress + dt / duration).min(1.);
        self.travel.advance(dt, FLIGHT);
        self.launch.advance(dt, FLIGHT);
        self.pages.advance(dt, PAGES);
    }

    /// Drawing only advances the animation, because a press may come in before the
    /// native window can follow.
    pub fn settle(&mut self) -> Option<Settled> {
        if self.moving() {
            return None;
        }
        match self.phase {
            Phase::Closing => {
                *self = Self::default();
                Some(Settled::Gone)
            }
            Phase::Keeping => Some(Settled::Kept),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    fn opened() -> Gesture {
        let mut gesture = Gesture::default();
        assert_eq!(gesture.press(), Press::Reveal);
        gesture.advance(ms(520));
        gesture
    }

    #[test]
    fn the_window_stays_while_held_and_goes_180ms_after_release() {
        let mut gesture = opened();
        assert!(!gesture.moving());
        assert_eq!(gesture.settle(), None);
        assert_eq!(gesture.pose(), Pose::OPEN);

        gesture.release(Release::MainKey);
        gesture.advance(ms(170));
        assert!(gesture.moving());
        assert_eq!(gesture.settle(), None);
        gesture.advance(ms(11));
        assert_eq!(gesture.settle(), Some(Settled::Gone));
        assert_eq!(gesture.settle(), None);
        assert_eq!(gesture.press(), Press::Reveal);
    }

    #[test]
    fn keep_peek_before_the_first_frame_never_switches_to_a_tile() {
        let mut gesture = Gesture::default();
        gesture.press();
        gesture.start_handoff();
        assert!(!gesture.needs_tile(true));
        gesture.release(Release::MainKey);
        assert!(gesture.needs_tile(false));
        assert_eq!(gesture.press(), Press::Keep);
        assert!(!gesture.needs_tile(true));
        assert!(!gesture.needs_tile(false));

        assert_eq!(gesture.press(), Press::Return);
        assert!(!gesture.needs_tile(true));
        assert!(gesture.needs_tile(false));
    }

    #[test]
    fn a_visible_main_window_flies_to_the_peek_in_240ms() {
        let mut gesture = Gesture::default();
        gesture.press();
        gesture.start_handoff();
        assert!(gesture.held());
        assert_eq!(gesture.pose().travel, 1.);
        assert_eq!(gesture.pose().pages, 1.);
        gesture.advance(ms(144));
        let midway = gesture.pose();
        assert_eq!(midway.tall, 1.);
        assert!(midway.pages < 0.02 && midway.travel > 0.05);
        gesture.advance(ms(96));
        assert!(gesture.pose().travel < 0.011);
        gesture.advance(ms(200));
        assert_eq!(gesture.pose(), Pose::OPEN);
        assert!(!gesture.moving());
    }

    #[test]
    fn releasing_in_flight_shrinks_and_keeps_moving_without_a_jump() {
        let mut gesture = Gesture::default();
        gesture.press();
        gesture.start_handoff();
        gesture.advance(ms(60));
        let moving = gesture.pose();
        gesture.release(Release::Interrupted);
        assert_eq!(gesture.pose(), moving);
        gesture.advance(ms(30));
        let closing = gesture.pose();
        assert!(closing.travel < moving.travel && closing.tall < moving.tall);
        assert_eq!(gesture.press(), Press::Continue);
        assert_eq!(gesture.pose(), closing);
        gesture.advance(ms(30));
        assert!(gesture.pose().travel < closing.travel);
        gesture.advance(ms(520));
        assert_eq!(gesture.pose(), Pose::OPEN);
    }

    #[test]
    fn keeping_a_shrinking_peek_flies_from_that_box_to_the_main_window() {
        let mut gesture = opened();
        gesture.release(Release::MainKey);
        gesture.advance(ms(90));
        let shrunk = gesture.pose();
        assert_eq!(gesture.press(), Press::Keep);
        assert_eq!(gesture.pose(), shrunk);
        assert!(!gesture.held());
        gesture.advance(ms(60));
        let flying = gesture.pose();
        assert!(flying.tall > shrunk.tall && flying.travel > 0.);
        assert_eq!(gesture.settle(), None);
        gesture.advance(ms(400));
        // Letting go of the second press must not close the main window.
        assert!(!gesture.release(Release::MainKey));
        assert!(!gesture.release(Release::Interrupted));
        assert_eq!(gesture.settle(), Some(Settled::Kept));
        let kept = gesture.pose();
        assert_eq!((kept.travel, kept.tall, kept.pages), (1., 1., 1.));
    }

    #[test]
    fn a_press_on_the_way_to_the_main_window_turns_back_without_a_jump() {
        let mut gesture = opened();
        gesture.release(Release::MainKey);
        gesture.advance(ms(60));
        gesture.press();
        gesture.advance(ms(80));
        let turned = gesture.pose();
        assert_eq!(gesture.press(), Press::Return);
        assert_eq!(gesture.pose(), turned);
        assert!(gesture.held());
        gesture.advance(ms(5));
        assert!(gesture.pose().travel > turned.travel);
        gesture.advance(ms(600));
        assert_eq!(gesture.pose(), Pose::OPEN);
        assert_eq!(gesture.settle(), None);
    }

    #[test]
    fn closing_shrinks_at_once_without_wobbling() {
        let mut gesture = opened();
        gesture.release(Release::MainKey);
        let mut last = gesture.pose().tall;
        for frame in 0..10 {
            gesture.advance(ms(16));
            let tall = gesture.pose().tall;
            assert!(tall < last - 0.005, "frame {frame}: {last} -> {tall}");
            last = tall;
        }
    }

    #[test]
    fn changing_direction_midway_never_jumps() {
        let mut gesture = Gesture::default();
        gesture.press();
        gesture.advance(ms(60));
        let pose = gesture.pose();
        gesture.release(Release::Interrupted);
        assert_eq!(gesture.pose(), pose);

        gesture.advance(ms(60));
        let pose = gesture.pose();
        // The stage is still up, so it need not be put up again.
        assert_eq!(gesture.press(), Press::Continue);
        assert_eq!(gesture.pose(), pose);
        gesture.advance(ms(520));
        assert_eq!(gesture.pose(), Pose::OPEN);
    }

    #[test]
    fn a_press_right_after_closing_reopens_the_same_stage() {
        let mut gesture = opened();
        gesture.release(Release::MainKey);
        gesture.advance(ms(200));
        assert_eq!(gesture.press(), Press::Continue);
        assert_eq!(gesture.settle(), None);
        assert!(gesture.moving());
    }

    #[test]
    fn pressing_again_while_closing_keeps_the_peek_once() {
        let mut gesture = opened();
        assert!(gesture.release(Release::MainKey));
        gesture.advance(ms(170));
        assert_eq!(gesture.press(), Press::Keep);
        assert!(!gesture.release(Release::MainKey));
        assert_eq!(gesture.press(), Press::Return);
    }

    #[test]
    fn releasing_alt_first_keeps_peeking_until_f_goes_up_but_rules_out_keep() {
        let mut gesture = opened();
        gesture.release(Release::Modifier);
        gesture.advance(ms(500));
        assert!(gesture.held());
        assert_eq!(gesture.pose(), Pose::OPEN);
        assert!(gesture.release(Release::MainKey));
        gesture.advance(ms(90));
        assert!(gesture.pose().tall < 1.);
        assert_eq!(gesture.press(), Press::Continue);
    }

    #[test]
    fn losing_a_modifier_while_closing_turns_the_next_press_into_a_new_peek() {
        let mut gesture = opened();
        assert!(gesture.release(Release::MainKey));
        gesture.advance(ms(100));
        let pose = gesture.pose();
        assert!(!gesture.release(Release::Modifier));
        assert!(!gesture.release(Release::MainKey));
        gesture.advance(ms(70));
        assert!(gesture.pose().tall < pose.tall);
        assert_eq!(gesture.press(), Press::Continue);
        gesture.advance(ms(520));
        assert!(gesture.release(Release::MainKey));
        gesture.advance(ms(180));
        assert_eq!(gesture.settle(), Some(Settled::Gone));
        assert!(gesture.gone());
    }

    #[test]
    fn only_the_first_release_counts() {
        let mut gesture = Gesture::default();
        gesture.release(Release::MainKey);
        assert_eq!(gesture.settle(), None);

        let mut gesture = opened();
        gesture.release(Release::MainKey);
        gesture.advance(ms(100));
        gesture.release(Release::MainKey);
        gesture.advance(ms(81));
        assert_eq!(gesture.settle(), Some(Settled::Gone));
    }
}
