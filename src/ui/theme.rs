mod palettes;
mod widgets;

use crate::settings::{Appearance, Layout, Scale};
use gpui_kit::{
    App, Rems, Window,
    component::{Theme, ThemeMode},
    px, rems,
};
use std::time::{Duration, Instant};

/// gpui-component sizes its widgets in rems of `Theme::font_size`, 16px by default.
const REM: f32 = 16.;
const MONO: f32 = 13.;

/// A Normal-mode pixel length that grows with the Large setting.
pub(super) fn dp(value: f32) -> Rems {
    rems(value / REM)
}

/// Device-independent pixels per `dp`, for painting outside the layout.
pub(super) fn scale(window: &Window) -> f32 {
    f32::from(window.rem_size()) / REM
}

/// Theme reloads may reset fonts, so the scale is always reapplied after the mode.
pub(crate) fn restyle(layout: &Layout, window: &mut Window, cx: &mut App) {
    let target = layout.theme.palette();
    if !cx.has_global::<Fade>() {
        cx.set_global(Fade::new(target));
    }
    apply(layout.theme, layout.scale, window, cx);
}

impl Appearance {
    fn mode(self) -> ThemeMode {
        match self {
            Self::FleetopLight
            | Self::GitHubLight
            | Self::SolarizedLight
            | Self::CatppuccinLatte
            | Self::VsCodeLightModern => ThemeMode::Light,
            _ => ThemeMode::Dark,
        }
    }
}

impl gpui_kit::Global for Fade {}

pub(super) fn apply(theme: Appearance, scale: Scale, window: &mut Window, cx: &mut App) {
    if Theme::global(cx).mode != theme.mode() {
        Theme::change(theme.mode(), Some(window), cx);
    }
    let fade = cx.global_mut::<Fade>();
    let running = fade.started.is_some();
    fade.retarget(theme.palette(), Instant::now());
    if !running && fade.started.is_some() {
        window.on_next_frame(frame);
    }
    publish(Some(scale), cx);
}

fn publish(scale: Option<Scale>, cx: &mut App) {
    let colors = palette(cx).widgets();
    Theme::update(cx, |theme| {
        theme.colors = colors;
        if let Some(scale) = scale {
            theme.font_size = px(REM * scale.factor());
            theme.mono_font_size = px(MONO * scale.factor());
        }
    });
}

fn frame(window: &mut Window, cx: &mut App) {
    let fade = cx.global_mut::<Fade>();
    if fade.advance(Instant::now()) {
        window.on_next_frame(frame);
    }
    publish(None, cx);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Palette {
    pub bg: u32,
    pub title: u32,
    pub panel: u32,
    pub raised: u32,
    pub line: u32,
    pub hover: u32,
    pub text: u32,
    pub secondary: u32,
    pub muted: u32,
    pub online: u32,
    pub error: u32,
    pub mine: u32,
    pub note: u32,
    pub ink: u32,
    pub highlight: u32,
    pub selected: u32,
    pub users: [u32; USER_COLORS],
}

const DARK: Palette = Palette {
    bg: 0x0b0c0e,
    title: 0x0e0f12,
    panel: 0x131418,
    raised: 0x181a1f,
    line: 0x292b31,
    hover: 0x454851,
    text: 0xededef,
    secondary: 0xa0a3aa,
    muted: 0x9497a0,
    online: 0x56d6a0,
    error: 0xf29b91,
    mine: 0x9da5ff,
    note: 0xf2c46d,
    ink: 0x0d0e1a,
    highlight: 0x232537,
    selected: 0x4cc2ff,
    users: [
        0x61c6b3, 0xf2ae78, 0xe497c4, 0xc0cc73, 0x75bceb, 0xcd98ed, 0xf39490,
    ],
};
const LIGHT: Palette = Palette {
    bg: 0xf5f6f8,
    title: 0xfafbfc,
    panel: 0xffffff,
    raised: 0xf7f8fa,
    line: 0xe3e5ea,
    hover: 0xb5b9c1,
    text: 0x16181d,
    secondary: 0x555a65,
    muted: 0x606572,
    online: 0x159662,
    error: 0xb72c30,
    mine: 0x484acb,
    note: 0xb7791f,
    ink: 0xffffff,
    highlight: 0xebedff,
    selected: 0x0a84c6,
    users: [
        0x00675a, 0x914410, 0x923163, 0x526300, 0x125c88, 0x793399, 0xa32f31,
    ],
};

#[test]
fn fade_retargets_from_the_last_frame() {
    let now = Instant::now();
    let mut fade = Fade::new(DARK);
    fade.retarget(LIGHT, now);
    let halfway = now + Duration::from_millis(100);
    fade.advance(halfway);
    assert_eq!(fade.current.bg, 0xd8d9db);
    let visible = fade.current;
    fade.retarget(DARK, halfway);
    fade.advance(halfway);
    assert_eq!(fade.current, visible);
    assert!(!fade.advance(halfway + Duration::from_millis(200)));
    assert_eq!(fade.current, DARK);
}

struct Fade {
    current: Palette,
    from: Palette,
    target: Palette,
    started: Option<Instant>,
}

impl Fade {
    fn new(current: Palette) -> Self {
        Self {
            current,
            from: current,
            target: current,
            started: None,
        }
    }

    fn retarget(&mut self, target: Palette, now: Instant) {
        if self.target != target {
            self.from = self.current;
            self.target = target;
            self.started = Some(now);
        }
    }

    fn advance(&mut self, now: Instant) -> bool {
        let Some(started) = self.started else {
            return false;
        };
        let t =
            now.duration_since(started).as_secs_f32() / Duration::from_millis(200).as_secs_f32();
        if t >= 1. {
            self.started = None;
            self.current = self.target;
            return false;
        }
        let weight = 1. - (1. - t).powi(3);
        let mix = |a: u32, b: u32| {
            let channel = |shift: u32| {
                let x = ((a >> shift) & 255) as f32;
                let y = ((b >> shift) & 255) as f32;
                ((x + (y - x) * weight).round() as u32) << shift
            };
            channel(16) | channel(8) | channel(0)
        };
        let (a, b) = (self.from, self.target);
        self.current = Palette {
            bg: mix(a.bg, b.bg),
            title: mix(a.title, b.title),
            panel: mix(a.panel, b.panel),
            raised: mix(a.raised, b.raised),
            line: mix(a.line, b.line),
            hover: mix(a.hover, b.hover),
            text: mix(a.text, b.text),
            secondary: mix(a.secondary, b.secondary),
            muted: mix(a.muted, b.muted),
            online: mix(a.online, b.online),
            error: mix(a.error, b.error),
            mine: mix(a.mine, b.mine),
            note: mix(a.note, b.note),
            ink: mix(a.ink, b.ink),
            highlight: mix(a.highlight, b.highlight),
            selected: mix(a.selected, b.selected),
            users: std::array::from_fn(|i| mix(a.users[i], b.users[i])),
        };
        true
    }
}

pub(super) type Colors = Palette;
pub(super) const USER_COLORS: usize = 7;

pub(super) fn palette(cx: &App) -> Colors {
    cx.global::<Fade>().current
}
