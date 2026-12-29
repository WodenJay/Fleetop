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
    pub travel: f32,
    /// Fraction of the distance still to fly from a minimized window.
    pub launch: f32,
    /// Opacity of the pages open in the main window. A peek shows only the grid.
    pub pages: f32,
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
            launch: 0.,
            pages: 0.,
            tall: share,
            wide: share,
            opacity: share,
            shadow: share,
        }
    }

    /// Springs from here to rest.
    pub fn opening(self, progress: f32) -> Self {
        if progress >= 1. {
            return Self::OPEN;
        }
        let toward = |from: f32, share: f32| from + (1. - from) * share;
        Self {
            travel: self.travel,
            pages: self.pages,
            launch: self.launch,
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
            travel: self.travel,
            pages: self.pages,
            launch: self.launch,
            tall: self.tall * left,
            wide: self.wide * left,
            // Fades only once the box is small.
            opacity: self.opacity * (left / 0.15).min(1.),
            shadow: self.shadow * left,
        }
    }

    /// Returns to full size from here, while the window flies.
    pub fn restoring(self, progress: f32) -> Self {
        let left = (1. - progress).powi(3);
        let toward = |from: f32| 1. - (1. - from) * left;
        Self {
            travel: self.travel,
            pages: self.pages,
            launch: self.launch,
            tall: toward(self.tall),
            wide: toward(self.wide),
            opacity: toward(self.opacity),
            shadow: toward(self.shadow),
        }
    }

    /// Fade early so a growing icon never obscures a readable grid.
    pub fn tile_opacity(self) -> f32 {
        let progress = ((1. - self.launch) * 4.).min(1.);
        progress * progress * (3. - 2. * progress)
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
    pub logo: Option<Bounds<Pixels>>,
}

/// Where the animation plays, in native desktop coordinates.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    /// The transparent native window. It never changes during the animation.
    pub stage: Bounds<DevicePixels>,
    /// The app at rest.
    pub content: Bounds<DevicePixels>,
    source: Bounds<DevicePixels>,
    launch: Option<Launch>,
    source_scale: f32,
    work_top: DevicePixels,
    scale: f32,
    /// The tallest the content may become. The stage has room for it from the start.
    cap: DevicePixels,
}

#[derive(Clone, Copy, Debug)]
struct Launch {
    bounds: Bounds<DevicePixels>,
    logo: bool,
}

impl Frame {
    pub fn peek(work: Bounds<DevicePixels>, scale: f32, width: Pixels) -> Self {
        let cap = |available: DevicePixels| available.0 as f32 * MAX_SHARE;
        let cap = size(cap(work.size.width), cap(work.size.height));
        let width = DevicePixels((f32::from(width) * scale).min(cap.width).round() as i32);
        let cap = DevicePixels(cap.height.round() as i32);
        let origin = point(
            work.left() + DevicePixels((work.size.width.0 - width.0) / 2),
            work.top() + device(TOP, scale),
        );
        let content = Bounds::new(origin, size(width, cap));
        let shadow = device(SHADOW_BLUR * 3., scale);
        let side = shadow + device_share(width, 0.03);
        let below = shadow + device(SHADOW_DROP, scale) + device_share(cap, 0.13);
        Self {
            // The box slides out from behind the screen edge, not from a screen above.
            stage: Bounds::from_corners(
                point(content.left() - side, work.top()),
                point(content.right() + side, content.bottom() + below),
            ),
            content,
            source: content,
            launch: None,
            source_scale: scale,
            work_top: work.top(),
            scale,
            cap,
        }
    }

    /// The share of the tallest height that content of `height` needs. `height` is in
    /// logical pixels of the peek's screen.
    pub fn share(&self, height: Pixels) -> f32 {
        ((f32::from(height) * self.scale).ceil() / self.cap.0 as f32).min(1.)
    }

    pub fn reflows(&self) -> bool {
        let width = |bounds: Bounds<DevicePixels>, scale| bounds.size.width.0 as f32 / scale;
        (width(self.content, self.scale) - width(self.source, self.source_scale)).abs() > 1.
    }

    /// Resizes the content to a `share` of the tallest height. Its top stays.
    pub fn resize(&mut self, share: f32) {
        self.content.size.height = DevicePixels((self.cap.0 as f32 * share).round() as i32);
    }

    /// The content within the stage, the only part that takes the pointer.
    pub fn hit(&self) -> Bounds<DevicePixels> {
        Bounds::new(self.content.origin - self.stage.origin, self.content.size)
    }

    /// Like `hit`, but down to where a menu or note of the content may hang.
    pub fn reach(&self) -> Bounds<DevicePixels> {
        let hit = self.hit();
        Bounds::new(hit.origin, size(hit.size.width, self.cap))
    }

    /// Keep the native window still, even when travelling between displays.
    pub fn extend_from(&mut self, main: Bounds<DevicePixels>, scale: f32) {
        self.source = main;
        self.source_scale = scale;
        let padding = device(SHADOW_BLUR * 3. + SHADOW_DROP, scale);
        self.stage = self.stage.union(&main.dilate(padding));
    }

    /// The taskbar button is larger than the icon at its centre.
    pub fn launch_from(&mut self, icon: Option<Bounds<DevicePixels>>, work: Bounds<DevicePixels>) {
        let side = device(20., self.scale);
        let origin = if let Some(button) = icon {
            Bounds::centered_at(button.center(), size(side, side))
        } else {
            let width = device_share(self.content.size.width, 0.17);
            Bounds::new(
                point(work.center().x - width / 2, work.bottom() - side),
                size(width, side),
            )
        };
        self.stage = self.stage.union(&origin);
        self.launch = Some(Launch {
            bounds: origin,
            logo: icon.is_some(),
        });
    }

    /// Stage-local bounds of the live app, before the spring or closing clip.
    pub fn layout(&self, pose: Pose, stage_scale: f32) -> Placement {
        let end = self.hit().to_pixels(stage_scale);
        let start = (self.source - self.stage.origin).to_pixels(stage_scale);
        let t = pose.travel;
        let towards = |from: Bounds<Pixels>, to: Bounds<Pixels>, t: f32| {
            Bounds::from_corners(
                from.origin + (to.origin - from.origin) * t,
                from.bottom_right() + (to.bottom_right() - from.bottom_right()) * t,
            )
        };
        let mut bounds = towards(end, start, t);
        let mut zoom = (self.scale + (self.source_scale - self.scale) * t) / stage_scale;
        let mut logo = None;
        if let Some(origin) = self.launch.filter(|_| pose.launch > 0.) {
            let launch = (origin.bounds - self.stage.origin).to_pixels(stage_scale);
            let width = bounds.size.width;
            bounds = towards(bounds, launch, pose.launch);
            // Preserve the grid's column count throughout the expansion.
            zoom *= bounds.size.width / width;
            if origin.logo && pose.tile_opacity() < 1. {
                let side = bounds.size.height.min(launch.size.height * 2.4);
                logo = Some(Bounds::centered_at(bounds.center(), size(side, side)));
            }
        }
        // A move may start on a display above the target, but the closing clip
        // still ends at the target screen edge.
        let top = (self.work_top - self.stage.top()).0 as f32;
        Placement {
            bounds,
            zoom,
            logo,
            clip_top: px(top * (1. - t) * (1. - pose.launch) / stage_scale),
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

    fn flying(travel: f32) -> Pose {
        Pose {
            travel,
            ..Pose::OPEN
        }
    }

    #[test]
    fn a_peek_is_centered_at_the_top_of_the_work_area_and_capped() {
        // A 150% screen left of the primary one, below a 60 px menu bar.
        let work = area(-3000, 60, 3000, 1900);
        let frame = Frame::peek(work, 1.5, px(1000.));
        assert_eq!(frame.content, area(-2250, 78, 1500, 1710));
        // The stage never spills onto a screen above.
        assert_eq!(frame.stage.origin.y, DevicePixels(60));
        assert_eq!(frame.layout(Pose::OPEN, 1.5).bounds.top(), px(12.));

        let frame = Frame::peek(work, 1.5, px(5000.));
        assert_eq!(frame.content, area(-2850, 78, 2700, 1710));
    }

    #[test]
    fn a_minimized_window_flies_from_its_icon_but_keep_peek_goes_home() {
        use crate::peek::gesture::{Gesture, Press, Release};
        use std::time::Duration;

        let work = area(0, 0, 1920, 1040);
        let home = area(80, 140, 1000, 600);
        let mut frame = Frame::peek(work, 1., px(1000.));
        frame.resize(frame.share(px(200.)));
        frame.extend_from(home, 1.);
        frame.launch_from(Some(area(18, 1040, 44, 40)), work);
        let desktop = |gesture: &Gesture| {
            frame.layout(gesture.pose(), 1.).bounds.to_device_pixels(1.) + frame.stage.origin
        };
        let mut gesture = Gesture::default();
        gesture.press();
        gesture.start_minimized();
        let icon = desktop(&gesture);
        assert_eq!(icon.center(), point(DevicePixels(40), DevicePixels(1060)));
        assert_eq!(frame.stage.intersect(&icon), icon);
        assert_eq!(
            frame.layout(gesture.pose(), 1.).logo.unwrap().size,
            size(px(20.), px(20.))
        );
        assert_eq!(gesture.pose().pages, 0.);
        gesture.advance(Duration::from_millis(60));
        let flying = desktop(&gesture);
        assert!(flying.top() < icon.top() && flying.top() > frame.content.top());
        assert!(
            flying.size.width > icon.size.width && flying.size.width < frame.content.size.width
        );
        gesture.release(Release::MainKey);
        gesture.advance(Duration::from_millis(30));
        let closing = desktop(&gesture);
        assert_eq!(gesture.press(), Press::Keep);
        assert_eq!(desktop(&gesture), closing);
        gesture.advance(Duration::from_millis(500));
        assert_eq!(desktop(&gesture), home);
    }

    #[test]
    fn missing_icon_launches_from_the_bottom_centre_without_a_logo() {
        let work = area(-1920, 0, 1920, 1040);
        let mut frame = Frame::peek(work, 1., px(1000.));
        frame.launch_from(None, work);
        let start = frame.layout(
            Pose {
                launch: 1.,
                ..Pose::OPEN
            },
            1.,
        );
        let bounds = start.bounds.to_device_pixels(1.) + frame.stage.origin;
        assert_eq!(bounds.center().x, work.center().x);
        assert_eq!(bounds.bottom(), work.bottom());
        assert!(start.logo.is_none());
    }

    #[test]
    fn a_move_covers_both_displays_and_interpolates_in_desktop_pixels() {
        let main = area(98, 402, 1000, 600);
        let mut frame = Frame::peek(area(-2400, 0, 2400, 1600), 1.5, px(1000.));
        frame.resize(frame.share(px(600.)));
        frame.extend_from(main, 1.);
        assert_eq!(frame.stage.intersect(&main), main);
        // The stage can inherit a different DPI from the pointer's screen.
        let desktop =
            |pose| frame.layout(pose, 1.).bounds.to_device_pixels(1.) + frame.stage.origin;
        assert_eq!(desktop(flying(1.)), main);
        assert_eq!(desktop(flying(0.25)), area(-1438, 114, 1375, 825));
        assert_eq!(desktop(Pose::OPEN), area(-1950, 18, 1500, 900));
    }

    #[test]
    fn a_move_scales_the_ui_and_restores_the_top_clip_on_the_lower_display() {
        let mut frame = Frame::peek(area(0, 0, 1920, 1080), 1., px(1000.));
        frame.extend_from(area(0, -1200, 1500, 900), 1.5);
        let start = frame.layout(flying(1.), 1.);
        assert_eq!(start.zoom, 1.5);
        assert!(start.clip_top <= start.bounds.top());
        assert_eq!(frame.layout(flying(0.25), 1.).zoom, 1.125);
        let end = frame.layout(Pose::OPEN.closing(0.3), 1.);
        assert_eq!(end.zoom, 1.);
        assert_eq!(end.clip_top, px(-frame.stage.top().0 as f32));
    }

    #[test]
    fn a_peek_is_as_tall_as_its_cards_up_to_the_cap() {
        let mut frame = Frame::peek(area(0, 0, 1920, 1000), 1., px(1000.));
        frame.resize(frame.share(px(300.)));
        assert_eq!(frame.content, area(460, 12, 1000, 300));
        assert_eq!(
            frame.layout(Pose::OPEN, 1.).bounds.size,
            size(px(1000.), px(300.))
        );
        assert_eq!(frame.hit(), area(102, 12, 1000, 300));
        assert_eq!(frame.reach(), area(102, 12, 1000, 900));

        frame.resize(frame.share(px(5000.)));
        assert_eq!(frame.content, area(460, 12, 1000, 900));
    }

    #[test]
    fn the_stage_leaves_room_for_overshoot_and_shadow() {
        let frame = Frame::peek(area(0, 0, 1920, 1040), 1., px(1000.));
        let Frame { stage, content, .. } = frame;
        let tallest = size(px(1000.), px(936.));
        let overshoot = Pose::CLOSED.opening(0.31).shape(tallest).height as i32;
        assert!(stage.bottom().0 >= content.top().0 + overshoot + 60);
        assert!(stage.left().0 <= content.left().0 - 12 - 60);
    }
}
