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

#[test]
fn only_system_tracks_the_desktop() {
    use WindowAppearance::*;
    assert!(Appearance::System.mode(VibrantDark).is_dark());
    assert!(!Appearance::System.mode(Light).is_dark());
    assert!(Appearance::Dark.mode(Light).is_dark());
    assert!(!Appearance::Light.mode(Dark).is_dark());
}
