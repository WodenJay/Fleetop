use crate::settings::Appearance;
use gpui_kit::{
    App, Window, WindowAppearance,
    component::{Theme, ThemeMode},
};

impl Appearance {
    fn mode(self, desktop: WindowAppearance) -> ThemeMode {
        match self {
            Self::Dark => ThemeMode::Dark,
            Self::Light => ThemeMode::Light,
            Self::System => desktop.into(),
        }
    }

    pub(crate) fn apply(self, window: &mut Window, cx: &mut App) {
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
