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
    /// A modifier went up or the shortcut was unregistered.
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
    /// Springing open, or resting open while the shortcut is held.
    Opening,
    /// Flying from the main window to the peek.
    Handoff,
    Closing(Release),
    /// Flying from the peek to the main window.
    Keeping,
}

/// Turns holding the shortcut into the pose of the window.
#[derive(Default)]
pub struct Gesture {
    phase: Phase,
    /// Where the current phase started, so that a change of direction never jumps.
    from: Pose,
    progress: f32,
    /// From the peek at 0 to the main window at 1.
    travel: Spring,
    /// How solid the pages of the main window are.
    pages: Spring,
}

impl Gesture {
    pub fn pose(&self) -> Pose {
        let mut pose = match self.phase {
            Phase::Gone => Pose::CLOSED,
            Phase::Opening => self.from.opening(self.progress),
            Phase::Handoff | Phase::Keeping => self.from.restoring(self.progress),
            Phase::Closing(_) => self.from.closing(self.progress),
        };
        pose.travel = self.travel.at();
        pose.pages = self.pages.at();
        pose
    }

    pub fn held(&self) -> bool {
        matches!(self.phase, Phase::Opening | Phase::Handoff)
    }

    pub fn gone(&self) -> bool {
        self.phase == Phase::Gone
    }

    /// Whether the animation has yet to reach its end.
    pub fn moving(&self) -> bool {
        match self.phase {
            Phase::Gone => false,
            // Nothing is left to see once the box is closed, wherever it was going.
            Phase::Closing(_) => self.progress < 1.,
            _ => self.progress < 1. || self.travel.moving() || self.pages.moving(),
        }
    }

    pub fn press(&mut self) -> Press {
        match self.phase {
            Phase::Gone => {
                self.start(Phase::Opening);
                Press::Reveal
            }
            Phase::Closing(Release::MainKey) if self.moving() => {
                self.start(Phase::Keeping);
                self.aim(1.);
                Press::Keep
            }
            Phase::Closing(_) => {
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

    pub fn start_handoff(&mut self) {
        *self = Self {
            phase: Phase::Handoff,
            from: Pose::OPEN,
            progress: 1.,
            travel: Spring::resting(1.),
            pages: Spring::resting(1.),
        };
        self.aim(0.);
    }

    /// The main window comes back with a page that the peek already shows.
    pub fn carry_page(&mut self) {
        self.pages = Spring::resting(1.);
    }

    /// Only the first release closes the stage to pointer input.
    pub fn release(&mut self, reason: Release) -> bool {
        if self.held() {
            self.start(Phase::Closing(reason));
            return true;
        }
        if matches!(self.phase, Phase::Closing(_)) && reason == Release::Interrupted {
            self.phase = Phase::Closing(reason);
        }
        false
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
            Phase::Closing(_) => CLOSE,
            Phase::Handoff | Phase::Keeping => FLIGHT,
        };
        let dt = dt.as_secs_f32();
        self.progress = (self.progress + dt / duration).min(1.);
        self.travel.advance(dt, FLIGHT);
        self.pages.advance(dt, PAGES);
    }

    /// Drawing only advances the animation, because a press may come in before the
    /// native window can follow.
    pub fn settle(&mut self) -> Option<Settled> {
        if self.moving() {
            return None;
        }
        match self.phase {
            Phase::Closing(_) => {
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
    fn losing_a_modifier_while_closing_turns_the_next_press_into_a_new_peek() {
        let mut gesture = opened();
        assert!(gesture.release(Release::MainKey));
        gesture.advance(ms(100));
        let pose = gesture.pose();
        assert!(!gesture.release(Release::Interrupted));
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
