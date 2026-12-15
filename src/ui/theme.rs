use crate::settings::{Appearance, Layout, Scale};
use gpui_kit::{
    App, Rems, Window, WindowAppearance,
    component::{Theme, ThemeMode},
    px, rems,
};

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
    layout.theme.apply(window, cx);
    layout.scale.apply(cx);
}

impl Scale {
    fn apply(self, cx: &mut App) {
        let factor = self.factor();
        Theme::update(cx, |theme| {
            theme.font_size = px(REM * factor);
            theme.mono_font_size = px(MONO * factor);
        });
    }
}

impl Appearance {
    fn mode(self, desktop: WindowAppearance) -> ThemeMode {
        match self {
            Self::Dark => ThemeMode::Dark,
            Self::Light => ThemeMode::Light,
            Self::System => desktop.into(),
        }
    }

    fn apply(self, window: &mut Window, cx: &mut App) {
        Theme::change(self.mode(window.appearance()), Some(window), cx);
    }
}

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
    pub ink: u32,
    pub highlight: u32,
    pub users: [u32; 7],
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
    ink: 0x0d0e1a,
    highlight: 0x232537,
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
    ink: 0xffffff,
    highlight: 0xebedff,
    users: [
        0x00675a, 0x914410, 0x923163, 0x526300, 0x125c88, 0x793399, 0xa32f31,
    ],
};

pub(super) type Colors = &'static Palette;

pub(super) fn palette(cx: &App) -> Colors {
    if Theme::global(cx).mode.is_dark() {
        &DARK
    } else {
        &LIGHT
    }
}

#[test]
fn only_system_tracks_the_desktop() {
    use WindowAppearance::*;
    assert!(Appearance::System.mode(VibrantDark).is_dark());
    assert!(!Appearance::System.mode(Light).is_dark());
    assert!(Appearance::Dark.mode(Light).is_dark());
    assert!(!Appearance::Light.mode(Dark).is_dark());
}
