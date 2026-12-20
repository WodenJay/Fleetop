use super::jelly::Pose;
use std::time::Duration;

/// Seconds.
const OPEN: f32 = 0.52;
const CLOSE: f32 = 0.18;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Gone,
    /// Springing open, or resting open while the shortcut is held.
    Opening,
    Closing,
}

/// Turns holding the shortcut into the pose of the window.
#[derive(Default)]
pub struct Gesture {
    phase: Phase,
    /// Where the current phase started, so that a change of direction never jumps.
    from: Pose,
    progress: f32,
}

impl Gesture {
    pub fn pose(&self) -> Pose {
        match self.phase {
            Phase::Gone => Pose::CLOSED,
            Phase::Opening => self.from.opening(self.progress),
            Phase::Closing => self.from.closing(self.progress),
        }
    }

    pub fn held(&self) -> bool {
        self.phase == Phase::Opening
    }

    /// Whether the animation has yet to reach its end.
    pub fn moving(&self) -> bool {
        self.phase != Phase::Gone && self.progress < 1.
    }

    /// Returns whether the stage must be put up first.
    pub fn press(&mut self) -> bool {
        let gone = self.phase == Phase::Gone;
        if !self.held() {
            self.start(Phase::Opening);
        }
        gone
    }

    pub fn release(&mut self) {
        if self.held() {
            self.start(Phase::Closing);
        }
    }

    fn start(&mut self, phase: Phase) {
        *self = Self {
            phase,
            from: self.pose(),
            progress: 0.,
        };
    }

    pub fn advance(&mut self, dt: Duration) {
        let duration = match self.phase {
            Phase::Gone => return,
            Phase::Opening => OPEN,
            Phase::Closing => CLOSE,
        };
        self.progress = (self.progress + dt.as_secs_f32() / duration).min(1.);
    }

    /// Returns whether the window is gone, so that the stage must come down. Drawing
    /// only advances the animation, because a press may come in before the native
    /// window can follow.
    pub fn settle(&mut self) -> bool {
        let gone = self.phase == Phase::Closing && !self.moving();
        if gone {
            *self = Self::default();
        }
        gone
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
        assert!(gesture.press());
        gesture.advance(ms(520));
        gesture
    }

    #[test]
    fn the_window_stays_while_held_and_goes_180ms_after_release() {
        let mut gesture = opened();
        assert!(!gesture.moving());
        assert!(!gesture.settle());
        assert_eq!(gesture.pose(), Pose::OPEN);

        gesture.release();
        gesture.advance(ms(170));
        assert!(gesture.moving());
        assert!(!gesture.settle());
        gesture.advance(ms(11));
        assert!(gesture.settle());
        assert!(!gesture.settle());
        assert!(gesture.press());
    }

    #[test]
    fn closing_shrinks_at_once_without_wobbling() {
        let mut gesture = opened();
        gesture.release();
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
        gesture.release();
        assert_eq!(gesture.pose(), pose);

        gesture.advance(ms(60));
        let pose = gesture.pose();
        // The stage is still up, so it need not be put up again.
        assert!(!gesture.press());
        assert_eq!(gesture.pose(), pose);
        gesture.advance(ms(520));
        assert_eq!(gesture.pose(), Pose::OPEN);
    }

    #[test]
    fn a_press_right_after_closing_reopens_the_same_stage() {
        let mut gesture = opened();
        gesture.release();
        gesture.advance(ms(200));
        assert!(!gesture.press());
        assert!(!gesture.settle());
        assert!(gesture.moving());
    }

    #[test]
    fn only_the_first_release_counts() {
        let mut gesture = Gesture::default();
        gesture.release();
        assert!(!gesture.settle());

        let mut gesture = opened();
        gesture.release();
        gesture.advance(ms(100));
        gesture.release();
        gesture.advance(ms(81));
        assert!(gesture.settle());
    }
}
