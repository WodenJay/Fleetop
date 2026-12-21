use gpui_kit::{Bounds, DevicePixels, Pixels, Size, point, px, size};

const BOUNCE: f32 = 0.35;
/// Gap between the window and the top of the screen.
const TOP: f32 = 12.;
/// How far above its final top edge the box starts.
const DROP: f32 = 28.;
/// Largest share of the work area a peek may cover.
const MAX_SHARE: f32 = 0.9;
pub const RADIUS: f32 = 12.;
/// GPUI blurs by standard deviation, which is half of a CSS blur radius.
pub const SHADOW_BLUR: f32 = 24.;
pub const SHADOW_DROP: f32 = 16.;

/// The rounded box that clips the live window content, relative to the top edge
/// of the content at rest.
#[derive(Clone, Copy, Debug)]
pub struct Shape {
    pub width: f32,
    pub height: f32,
    pub top: f32,
    pub opacity: f32,
    pub shadow: f32,
}

/// How far the box is open: 0 is closed and 1 is at rest. Springs go past 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub tall: f32,
    /// Fraction of the distance back to the main window.
    pub(super) travel: f32,
    wide: f32,
    opacity: f32,
    shadow: f32,
}

impl Default for Pose {
    fn default() -> Self {
        Self::CLOSED
    }
}

impl Pose {
    pub const CLOSED: Self = Self::all(0.);
    pub const OPEN: Self = Self::all(1.);

    const fn all(share: f32) -> Self {
        Self {
            travel: 0.,
            tall: share,
            wide: share,
            opacity: share,
            shadow: share,
        }
    }

    pub fn moving(progress: f32) -> Self {
        Self {
            travel: remaining(progress),
            ..Self::OPEN
        }
    }

    /// Springs from here to rest.
    pub fn opening(self, progress: f32) -> Self {
        if progress >= 1. {
            return Self::OPEN;
        }
        let toward = |from: f32, share: f32| from + (1. - from) * share;
        Self {
            travel: self.travel * remaining(progress),
            // Height leads and bounces harder; width follows about 7% later.
            tall: toward(self.tall, spring(progress, BOUNCE + 0.3)),
            wide: toward(self.wide, spring(1. - (1. - progress) / 0.93, BOUNCE)),
            opacity: toward(self.opacity, (progress / 0.12).min(1.)),
            shadow: toward(self.shadow, (progress / 0.5).min(1.)),
        }
    }

    /// Shrinks from here. A spring played backwards would first wobble in place for
    /// most of its time, which feels like a delay.
    pub fn closing(self, progress: f32) -> Self {
        let left = remaining(progress);
        Self {
            travel: self.travel * left,
            tall: self.tall * left,
            wide: self.wide * left,
            // Fades only once the box is small.
            opacity: self.opacity * (left / 0.15).min(1.),
            shadow: self.shadow * left,
        }
    }

    pub fn shape(self, size: Size<Pixels>) -> Shape {
        Shape {
            width: f32::from(size.width) * (0.22 + 0.78 * self.wide),
            height: f32::from(size.height) * self.tall.max(0.),
            top: DROP * (self.tall.clamp(0., 1.) - 1.),
            opacity: self.opacity,
            shadow: self.shadow,
        }
    }
}

fn remaining(progress: f32) -> f32 {
    (1. - progress).powi(2)
}

/// Under-damped spring that settles at exactly 1.
fn spring(t: f32, bounce: f32) -> f32 {
    if t <= 0. {
        return 0.;
    }
    if t >= 1. {
        return 1.;
    }
    let damping = 0.95 - 0.6 * bounce;
    let frequency = 6.9 / damping;
    let damped = frequency * (1. - damping * damping).sqrt();
    let decay = damping * frequency;
    1. - (-decay * t).exp() * ((damped * t).cos() + decay / damped * (damped * t).sin())
}

/// Where and at what scale to draw the live app within the stage.
#[derive(Clone, Copy, Debug)]
pub struct Placement {
    pub bounds: Bounds<Pixels>,
    pub zoom: f32,
    pub clip_top: Pixels,
}

/// Where the animation plays, in native desktop coordinates.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    /// The transparent native window. It never changes during the animation.
    pub stage: Bounds<DevicePixels>,
    /// The app at rest.
    pub content: Bounds<DevicePixels>,
    source: Bounds<DevicePixels>,
    source_scale: f32,
    work_top: DevicePixels,
    scale: f32,
    /// The tallest the content may become.
    cap: DevicePixels,
}

impl Frame {
    pub fn peek(work: Bounds<DevicePixels>, scale: f32, window: Size<Pixels>) -> Self {
        let cap = |available: DevicePixels| available.0 as f32 * MAX_SHARE;
        let fit = |length: Pixels, available: DevicePixels| {
            let length = (f32::from(length) * scale).min(cap(available));
            DevicePixels(length.round() as i32)
        };
        let size = size(
            fit(window.width, work.size.width),
            fit(window.height, work.size.height),
        );
        let cap = DevicePixels(cap(work.size.height).round() as i32);
        let origin = point(
            work.left() + DevicePixels((work.size.width.0 - size.width.0) / 2),
            work.top() + device(TOP, scale),
        );
        let content = Bounds::new(origin, size);
        let shadow = device(SHADOW_BLUR * 3., scale);
        let side = shadow + device_share(size.width, 0.03);
        let below = shadow + device(SHADOW_DROP, scale) + device_share(size.height, 0.13);
        // Leaving a tile may grow the content up to the cap while it shows.
        let bottom = (content.bottom() + below).max(content.top() + cap + shadow);
        Self {
            // The box slides out from behind the screen edge, not from a screen above.
            stage: Bounds::from_corners(
                point(content.left() - side, work.top()),
                point(content.right() + side, bottom),
            ),
            content,
            source: content,
            source_scale: scale,
            work_top: work.top(),
            scale,
            cap,
        }
    }

    /// Resizes the content to `height` of the main window, as far as the cap allows.
    pub fn fit_height(&mut self, height: Pixels) {
        let height = (f32::from(height) * self.scale).round() as i32;
        self.content.size.height = DevicePixels(height.min(self.cap.0));
    }

    /// The content within the stage, the only part that takes the pointer.
    pub fn hit(&self) -> Bounds<DevicePixels> {
        Bounds::new(self.content.origin - self.stage.origin, self.content.size)
    }

    /// Keep the native window still, even when travelling between displays.
    pub fn extend_from(&mut self, main: Bounds<DevicePixels>, scale: f32) {
        self.source = main;
        self.source_scale = scale;
        let padding = device(SHADOW_BLUR * 3. + SHADOW_DROP, scale);
        self.stage = self.stage.union(&main.dilate(padding));
    }

    /// Stage-local bounds of the live app, before the spring or closing clip.
    pub fn layout(&self, pose: Pose, stage_scale: f32) -> Placement {
        let end = self.hit().to_pixels(stage_scale);
        let start = (self.source - self.stage.origin).to_pixels(stage_scale);
        let t = pose.travel;
        let bounds = Bounds::from_corners(
            end.origin + (start.origin - end.origin) * t,
            end.bottom_right() + (start.bottom_right() - end.bottom_right()) * t,
        );
        // A move may start on a display above the target, but the closing clip
        // still ends at the target screen edge.
        let top = (self.work_top - self.stage.top()).0 as f32;
        Placement {
            bounds,
            zoom: (self.scale + (self.source_scale - self.scale) * t) / stage_scale,
            clip_top: px(top * (1. - t) / stage_scale),
        }
    }
}

fn device(length: f32, scale: f32) -> DevicePixels {
    DevicePixels((length * scale).round() as i32)
}

fn device_share(length: DevicePixels, share: f32) -> DevicePixels {
    DevicePixels((length.0 as f32 * share).ceil() as i32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{point, px, size};

    /// Values printed by the prototype's "Jelly live" for a 1000 x 500 window.
    #[test]
    fn shape_matches_the_prototype() {
        for (progress, [width, height, top, opacity, shadow]) in [
            (0., [220., 0., -28., 0., 0.]),
            (0.06, [220., 101.15, -22.336, 0.5, 0.12]),
            (0.15, [386.85, 373.02, -7.111, 1., 0.3]),
            (0.31, [861.81, 559.78, 0., 1., 0.62]),
            (0.54, [1024.58, 497.03, -0.166, 1., 1.]),
            (1., [1000., 500., 0., 1., 1.]),
        ] {
            let shape = Pose::CLOSED
                .opening(progress)
                .shape(size(px(1000.), px(500.)));
            for (got, want) in [
                (shape.width, width),
                (shape.height, height),
                (shape.top, top),
                (shape.opacity, opacity),
                (shape.shadow, shadow),
            ] {
                assert!((got - want).abs() < 0.02, "{progress}: {shape:?}");
            }
        }
    }

    fn area(x: i32, y: i32, width: i32, height: i32) -> Bounds<DevicePixels> {
        Bounds::new(
            point(DevicePixels(x), DevicePixels(y)),
            size(DevicePixels(width), DevicePixels(height)),
        )
    }

    #[test]
    fn a_peek_is_centered_at_the_top_of_the_work_area_and_capped() {
        // A 150% screen left of the primary one, below a 60 px menu bar.
        let work = area(-3000, 60, 3000, 1900);
        let frame = Frame::peek(work, 1.5, size(px(1000.), px(600.)));
        assert_eq!(frame.content, area(-2250, 78, 1500, 900));
        // The stage never spills onto a screen above.
        assert_eq!(frame.stage.origin.y, DevicePixels(60));
        assert_eq!(frame.layout(Pose::OPEN, 1.5).bounds.top(), px(12.));

        let frame = Frame::peek(work, 1.5, size(px(5000.), px(5000.)));
        assert_eq!(frame.content, area(-2850, 78, 2700, 1710));
    }

    #[test]
    fn a_move_covers_both_displays_and_interpolates_in_desktop_pixels() {
        let main = area(98, 402, 1000, 600);
        let mut frame = Frame::peek(area(-2400, 0, 2400, 1600), 1.5, size(px(1000.), px(600.)));
        frame.extend_from(main, 1.);
        assert_eq!(frame.stage.intersect(&main), main);
        // The stage can inherit a different DPI from the pointer's screen.
        let desktop =
            |pose| frame.layout(pose, 1.).bounds.to_device_pixels(1.) + frame.stage.origin;
        assert_eq!(desktop(Pose::moving(0.)), main);
        assert_eq!(desktop(Pose::moving(0.5)), area(-1438, 114, 1375, 825));
        assert_eq!(desktop(Pose::OPEN), area(-1950, 18, 1500, 900));
    }

    #[test]
    fn a_move_scales_the_ui_and_restores_the_top_clip_on_the_lower_display() {
        let mut frame = Frame::peek(area(0, 0, 1920, 1080), 1., size(px(1000.), px(600.)));
        frame.extend_from(area(0, -1200, 1500, 900), 1.5);
        let start = frame.layout(Pose::moving(0.), 1.);
        assert_eq!(start.zoom, 1.5);
        assert!(start.clip_top <= start.bounds.top());
        assert_eq!(frame.layout(Pose::moving(0.5), 1.).zoom, 1.125);
        let end = frame.layout(Pose::OPEN.closing(0.3), 1.);
        assert_eq!(end.zoom, 1.);
        assert_eq!(end.clip_top, px(-frame.stage.top().0 as f32));
    }

    #[test]
    fn a_tile_in_a_peek_keeps_its_top_and_never_grows_past_the_cap() {
        let mut frame = Frame::peek(area(0, 0, 1920, 1000), 1., size(px(1000.), px(500.)));

        frame.fit_height(px(300.));
        assert_eq!(frame.content, area(460, 12, 1000, 300));
        assert_eq!(
            frame.layout(Pose::OPEN, 1.).bounds.size,
            size(px(1000.), px(300.))
        );

        frame.fit_height(px(5000.));
        assert_eq!(frame.content, area(460, 12, 1000, 900));
        // The stage was made tall enough for that from the start.
        assert!(frame.stage.bottom().0 >= 912 + SHADOW_DROP as i32);
        assert_eq!(frame.hit(), area(102, 12, 1000, 900));
    }

    #[test]
    fn the_stage_leaves_room_for_overshoot_and_shadow() {
        let window = size(px(1000.), px(500.));
        let Frame { stage, content, .. } = Frame::peek(area(0, 0, 1920, 1040), 1., window);
        let overshoot = Pose::CLOSED.opening(0.31).shape(window).height as i32;
        assert!(stage.bottom().0 >= content.top().0 + overshoot + 60);
        assert!(stage.left().0 <= content.left().0 - 12 - 60);
    }
}
