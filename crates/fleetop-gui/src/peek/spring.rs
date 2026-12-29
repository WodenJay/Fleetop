/// A critically damped value. It never bounces, and keeps its velocity when aimed
/// elsewhere on the way.
#[derive(Clone, Copy, Debug, Default)]
pub struct Spring {
    at: f32,
    target: f32,
    /// Per second.
    velocity: f32,
}

impl Spring {
    pub fn resting(at: f32) -> Self {
        Self {
            at,
            target: at,
            velocity: 0.,
        }
    }

    pub fn at(&self) -> f32 {
        self.at
    }

    pub fn moving(&self) -> bool {
        self.at != self.target
    }

    pub fn aim(&mut self, target: f32) {
        self.target = target;
    }

    /// Covers 99% of the way from rest in `duration` seconds.
    pub fn advance(&mut self, dt: f32, duration: f32) {
        if !self.moving() {
            return;
        }
        // Exact solution, independent of the frame rate.
        let frequency = 6.64 / duration;
        let decay = (-frequency * dt).exp();
        let left = self.at - self.target;
        let slope = self.velocity + left * frequency;
        let now = (left + slope * dt) * decay;
        self.velocity = (self.velocity - slope * frequency * dt) * decay;
        // An old velocity could carry it past a target that is now closer.
        let arrived = now.abs() < 5e-4 && self.velocity.abs() < 0.03;
        if arrived || now * left < 0. {
            *self = Self::resting(self.target);
        } else {
            self.at = self.target + now;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Spring;

    #[test]
    fn arrives_without_a_bounce_whatever_the_frame_rate() {
        for frame in [0.004, 0.016, 0.048] {
            let mut spring = Spring::resting(1.);
            spring.aim(0.);
            let mut last = 1.;
            for _ in 0..(0.24_f32 / frame).round() as u32 {
                spring.advance(frame, 0.24);
                assert!(spring.at() < last && spring.at() >= 0.);
                last = spring.at();
            }
            assert!((last - 0.01).abs() < 0.001, "{last}");
            spring.advance(0.24, 0.24);
            assert_eq!(spring.at(), 0.);
            assert!(!spring.moving());
        }
    }

    #[test]
    fn keeps_its_momentum_when_turned_around() {
        let mut spring = Spring::resting(1.);
        spring.aim(0.);
        spring.advance(0.06, 0.24);
        let turned = spring.at();
        spring.aim(1.);
        assert_eq!(spring.at(), turned);
        spring.advance(0.005, 0.24);
        assert!(spring.at() < turned);
        spring.advance(0.5, 0.24);
        assert_eq!(spring.at(), 1.);
    }
}
