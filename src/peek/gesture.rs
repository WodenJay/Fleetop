use std::time::{Duration, Instant};

/// A press no longer than this pins the window instead of peeking.
const TAP: Duration = Duration::from_millis(200);
const DURATION: f32 = 0.52;

/// Where the main window is when the shortcut goes down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Main {
    Hidden,
    Front,
    /// Shown, but minimized or not the active window.
    Behind,
}

/// What the native windows must do next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Put the empty stage on the pointer's screen.
    Reveal,
    /// Put the stage over the main window, then hide the main window.
    Cover,
    /// Bring the main window to the front.
    Raise,
    /// The entrance finished for good: swap the stage for the main window.
    Land,
    /// The rewind finished: hide the stage.
    Vanish,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Intent {
    Reveal,
    /// `tap_only` leaves a window alone that the shortcut did not open.
    Close {
        tap_only: bool,
    },
    Raise,
}

/// Turns shortcut presses into one reversible animation progress.
#[derive(Default)]
pub struct Gesture {
    press: Option<(Intent, Instant)>,
    progress: f32,
    /// 1 plays, -1 rewinds and 0 rests.
    direction: f32,
    on_stage: bool,
    pinned: bool,
}

impl Gesture {
    pub fn progress(&self) -> f32 {
        self.progress
    }

    /// Whether the animation has yet to reach the end it is heading for.
    pub fn moving(&self) -> bool {
        (self.direction > 0. && self.progress < 1.) || (self.direction < 0. && self.progress > 0.)
    }

    pub fn press(&mut self, main: Main, at: Instant) -> Option<Step> {
        let close = Intent::Close {
            tap_only: !self.pinned,
        };
        let (intent, step) = if self.on_stage {
            if self.pinned {
                (close, None)
            } else {
                self.direction = 1.;
                (Intent::Reveal, None)
            }
        } else {
            match main {
                Main::Hidden => {
                    *self = Self {
                        direction: 1.,
                        on_stage: true,
                        ..Self::default()
                    };
                    (Intent::Reveal, Some(Step::Reveal))
                }
                Main::Front => (close, None),
                Main::Behind => (Intent::Raise, None),
            }
        };
        self.press = Some((intent, at));
        step
    }

    pub fn release(&mut self, at: Instant) -> Option<Step> {
        let (intent, pressed) = self.press.take()?;
        let tap = at.saturating_duration_since(pressed) <= TAP;
        match intent {
            Intent::Reveal if tap => {
                self.pinned = true;
                self.settle()
            }
            Intent::Reveal => {
                self.direction = -1.;
                self.settle()
            }
            Intent::Close { tap_only } if tap || !tap_only => {
                self.pinned = false;
                self.direction = -1.;
                if self.on_stage {
                    return self.settle();
                }
                self.on_stage = true;
                self.progress = 1.;
                Some(Step::Cover)
            }
            Intent::Raise if tap => Some(Step::Raise),
            Intent::Close { .. } | Intent::Raise => None,
        }
    }

    /// The shortcut was unregistered, so its release will never arrive.
    pub fn cancel(&mut self) {
        if let Some((Intent::Reveal, _)) = self.press.take() {
            self.direction = -1.;
        }
    }

    pub fn advance(&mut self, dt: Duration) {
        let step = self.direction * dt.as_secs_f32() / DURATION;
        self.progress = (self.progress + step).clamp(0., 1.);
    }

    /// Ends an animation that has arrived. Drawing only advances it, because a press
    /// may come in before the native windows can follow. A pending press may also
    /// close a pinned window, so that one lands only once nothing is held.
    pub fn settle(&mut self) -> Option<Step> {
        if !self.on_stage {
            return None;
        }
        if self.direction < 0. && self.progress == 0. {
            *self = Self::default();
            return Some(Step::Vanish);
        }
        if self.direction >= 0. && self.progress == 1. {
            self.direction = 0.;
            if self.pinned && self.press.is_none() {
                self.on_stage = false;
                return Some(Step::Land);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: Duration = Duration::from_millis(520);

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    fn play(gesture: &mut Gesture, time: Duration) -> Option<Step> {
        gesture.advance(time);
        gesture.settle()
    }

    /// Holds the shortcut for `held` while the animation plays.
    fn hold(gesture: &mut Gesture, main: Main, held: u64) -> [Option<Step>; 3] {
        let at = Instant::now();
        [
            gesture.press(main, at),
            play(gesture, ms(held)),
            gesture.release(at + ms(held)),
        ]
    }

    fn pinned() -> Gesture {
        let mut gesture = Gesture::default();
        hold(&mut gesture, Main::Hidden, 100);
        assert_eq!(play(&mut gesture, FULL), Some(Step::Land));
        gesture
    }

    #[test]
    fn holding_peeks_until_release_then_rewinds() {
        let mut gesture = Gesture::default();
        assert_eq!(
            hold(&mut gesture, Main::Hidden, 900),
            [Some(Step::Reveal), None, None]
        );
        assert_eq!(gesture.progress(), 1.);
        assert_eq!(play(&mut gesture, ms(260)), None);
        assert!((gesture.progress() - 0.5).abs() < 1e-4);
        assert_eq!(play(&mut gesture, FULL), Some(Step::Vanish));
    }

    #[test]
    fn releasing_midway_rewinds_from_there_and_pressing_again_replays_from_there() {
        let mut gesture = Gesture::default();
        hold(&mut gesture, Main::Hidden, 260);
        gesture.advance(ms(52));
        assert!((gesture.progress() - 0.4).abs() < 1e-4);
        // The stage is still up, so nothing native happens.
        assert_eq!(gesture.press(Main::Hidden, Instant::now()), None);
        gesture.advance(ms(52));
        assert!((gesture.progress() - 0.5).abs() < 1e-4);
    }

    #[test]
    fn a_press_right_at_the_end_still_reverses_the_animation() {
        let mut gesture = Gesture::default();
        hold(&mut gesture, Main::Hidden, 300);
        gesture.advance(FULL);
        assert_eq!(gesture.press(Main::Hidden, Instant::now()), None);
        assert_eq!(gesture.settle(), None);
        assert!(gesture.moving());

        let mut gesture = Gesture::default();
        hold(&mut gesture, Main::Hidden, 100);
        gesture.advance(FULL);
        let at = Instant::now();
        assert_eq!(gesture.press(Main::Hidden, at), None);
        assert_eq!(gesture.settle(), None);
        assert_eq!(gesture.release(at), None);
        assert_eq!(play(&mut gesture, FULL), Some(Step::Vanish));
    }

    #[test]
    fn a_tap_up_to_200ms_pins_the_window() {
        for (held, end) in [(200, Step::Land), (201, Step::Vanish)] {
            let mut gesture = Gesture::default();
            hold(&mut gesture, Main::Hidden, held);
            assert_eq!(play(&mut gesture, FULL), Some(end), "{held} ms");
            assert!(!gesture.moving());
        }
    }

    #[test]
    fn any_press_closes_a_pinned_window_on_release() {
        for held in [100, 900] {
            assert_eq!(
                hold(&mut pinned(), Main::Front, held),
                [None, None, Some(Step::Cover)],
                "{held} ms"
            );
        }
        // Still landing: rewind without ever showing the main window.
        let mut gesture = Gesture::default();
        hold(&mut gesture, Main::Hidden, 100);
        assert_eq!(hold(&mut gesture, Main::Hidden, 900), [None, None, None]);
        assert_eq!(play(&mut gesture, FULL), Some(Step::Vanish));
    }

    #[test]
    fn a_window_opened_elsewhere_closes_on_a_tap_and_ignores_a_hold() {
        let mut gesture = Gesture::default();
        assert_eq!(hold(&mut gesture, Main::Front, 900), [None, None, None]);
        assert_eq!(
            hold(&mut gesture, Main::Front, 100),
            [None, None, Some(Step::Cover)]
        );
        assert_eq!(gesture.progress(), 1.);
        assert_eq!(play(&mut gesture, FULL), Some(Step::Vanish));
    }

    #[test]
    fn a_tap_raises_a_covered_window_even_when_pinned() {
        for mut gesture in [Gesture::default(), pinned()] {
            assert_eq!(hold(&mut gesture, Main::Behind, 900), [None, None, None]);
            assert_eq!(
                hold(&mut gesture, Main::Behind, 100),
                [None, None, Some(Step::Raise)]
            );
        }
    }

    #[test]
    fn losing_the_shortcut_rewinds_a_peek_but_keeps_a_pinned_window() {
        let mut gesture = Gesture::default();
        gesture.press(Main::Hidden, Instant::now());
        gesture.advance(FULL);
        gesture.cancel();
        assert_eq!(play(&mut gesture, FULL), Some(Step::Vanish));

        // A press that would have closed it landed the window instead.
        let mut gesture = Gesture::default();
        hold(&mut gesture, Main::Hidden, 100);
        gesture.press(Main::Hidden, Instant::now());
        assert_eq!(play(&mut gesture, FULL), None);
        gesture.cancel();
        assert_eq!(gesture.settle(), Some(Step::Land));
        assert_eq!(gesture.release(Instant::now()), None);
    }
}
