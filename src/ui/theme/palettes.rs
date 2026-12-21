use super::{Appearance, PICKED_USER_COLORS, Palette, USER_COLORS, spread::fill_users};
use gpui_kit::component::ThemeMode;
use std::sync::OnceLock;

/// The zero tail never leaves `palette`, which fills it before caching.
fn seed_users(colors: [u32; PICKED_USER_COLORS]) -> [u32; USER_COLORS] {
    let mut users = [0; USER_COLORS];
    users[..PICKED_USER_COLORS].copy_from_slice(&colors);
    users
}

impl Appearance {
    pub(in crate::ui) const ALL: [Self; 15] = [
        Self::FleetopDark,
        Self::FleetopLight,
        Self::CatppuccinLatte,
        Self::CatppuccinMocha,
        Self::Dracula,
        Self::GitHubDark,
        Self::GitHubLight,
        Self::GruvboxDark,
        Self::Nord,
        Self::OneDark,
        Self::SolarizedDark,
        Self::SolarizedLight,
        Self::TokyoNight,
        Self::VsCodeDarkModern,
        Self::VsCodeLightModern,
    ];

    pub(in crate::ui) fn name(self) -> &'static str {
        match self {
            Self::FleetopDark => "Fleetop Dark",
            Self::FleetopLight => "Fleetop Light",
            Self::CatppuccinLatte => "Catppuccin Latte",
            Self::CatppuccinMocha => "Catppuccin Mocha",
            Self::Dracula => "Dracula",
            Self::GitHubDark => "GitHub Dark",
            Self::GitHubLight => "GitHub Light",
            Self::GruvboxDark => "Gruvbox Dark",
            Self::Nord => "Nord",
            Self::OneDark => "One Dark",
            Self::SolarizedDark => "Solarized Dark",
            Self::SolarizedLight => "Solarized Light",
            Self::TokyoNight => "Tokyo Night",
            Self::VsCodeDarkModern => "VS Code Dark Modern",
            Self::VsCodeLightModern => "VS Code Light Modern",
        }
    }

    pub(super) fn mode(self) -> ThemeMode {
        match self {
            Self::FleetopLight
            | Self::CatppuccinLatte
            | Self::GitHubLight
            | Self::SolarizedLight
            | Self::VsCodeLightModern => ThemeMode::Light,
            Self::FleetopDark
            | Self::CatppuccinMocha
            | Self::Dracula
            | Self::GitHubDark
            | Self::GruvboxDark
            | Self::Nord
            | Self::OneDark
            | Self::SolarizedDark
            | Self::TokyoNight
            | Self::VsCodeDarkModern => ThemeMode::Dark,
        }
    }

    /// Generating the extra user colors scans the color space, so it runs once per theme.
    pub(in crate::ui) fn palette(self) -> Palette {
        static PALETTES: [OnceLock<Palette>; Appearance::ALL.len()] =
            [const { OnceLock::new() }; Appearance::ALL.len()];
        *PALETTES[self as usize].get_or_init(|| {
            let mut p = self.hand_picked();
            fill_users(&mut p);
            p
        })
    }

    fn hand_picked(self) -> Palette {
        match self {
            Self::FleetopDark => Palette {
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
                users: seed_users([
                    0x61c6b3, 0xf2ae78, 0xe497c4, 0xc0cc73, 0x60c4f8, 0xd488fc, 0xf88478,
                ]),
            },
            Self::FleetopLight => Palette {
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
                users: seed_users([
                    0x00675a, 0x885000, 0x923163, 0x526300, 0x125c88, 0x793399, 0xac2824,
                ]),
            },
            Self::CatppuccinLatte => Palette {
                bg: 0xeff1f5,
                title: 0xdce0e8,
                panel: 0xe6e9ef,
                raised: 0xeff1f5,
                line: 0xccd0da,
                hover: 0xacb0be,
                text: 0x4c4f69,
                secondary: 0x55586e,
                muted: 0x5f6275,
                online: 0x2d701e,
                error: 0xc50e36,
                mine: 0x1a5ad8,
                note: 0xa96512,
                ink: 0xffffff,
                highlight: 0xdce0f5,
                selected: 0x8839ef,
                users: seed_users([
                    0x116e73, 0xaa4307, 0x91497e, 0x2d701e, 0x205898, 0x7e35de, 0xc50e36,
                ]),
            },
            Self::CatppuccinMocha => Palette {
                bg: 0x1e1e2e,
                title: 0x11111b,
                panel: 0x181825,
                raised: 0x313244,
                line: 0x45475a,
                hover: 0x585b70,
                text: 0xcdd6f4,
                secondary: 0xbac2de,
                muted: 0xa6adc8,
                online: 0xa6e3a1,
                error: 0xf38ba8,
                mine: 0xcba6f7,
                note: 0xf9e2af,
                ink: 0x11111b,
                highlight: 0x36344f,
                selected: 0x89dceb,
                users: seed_users([
                    0x88e0e8, 0xfab387, 0xf5c2e7, 0xa6e3a1, 0x89b4fa, 0xf9e2af, 0xf38ba8,
                ]),
            },
            Self::Dracula => Palette {
                bg: 0x282a36,
                title: 0x191a21,
                panel: 0x21222c,
                raised: 0x303341,
                line: 0x44475a,
                hover: 0x6272a4,
                text: 0xf8f8f2,
                secondary: 0xd6d9ed,
                muted: 0x9da5c5,
                online: 0x50fa7b,
                error: 0xff7a7a,
                mine: 0xbd93f9,
                note: 0xffb86c,
                ink: 0x191a21,
                highlight: 0x39374f,
                selected: 0xff79c6,
                users: seed_users([
                    0x8be9fd, 0xffb86c, 0xff79c6, 0x50fa7b, 0x7fb0ff, 0xf1fa8c, 0xff7a7a,
                ]),
            },
            Self::GitHubDark => Palette {
                bg: 0x0d1117,
                title: 0x010409,
                panel: 0x161b22,
                raised: 0x21262d,
                line: 0x30363d,
                hover: 0x484f58,
                text: 0xe6edf3,
                secondary: 0xb1bac4,
                muted: 0x8b949e,
                online: 0x3fb950,
                error: 0xf85b54,
                mine: 0x58a6ff,
                note: 0xe3b341,
                ink: 0x0d1117,
                highlight: 0x162b44,
                selected: 0xbc8cff,
                users: seed_users([
                    0x39d353, 0xffa657, 0xdd69a7, 0xd4bc28, 0x88c4f8, 0xbc8cff, 0xff7b72,
                ]),
            },
            Self::GitHubLight => Palette {
                bg: 0xffffff,
                title: 0xf6f8fa,
                panel: 0xf6f8fa,
                raised: 0xffffff,
                line: 0xd0d7de,
                hover: 0xafb8c1,
                text: 0x1f2328,
                secondary: 0x424a53,
                muted: 0x656d76,
                online: 0x1a7e36,
                error: 0xcf222e,
                mine: 0x0969da,
                note: 0x9a6700,
                ink: 0xffffff,
                highlight: 0xddf4ff,
                selected: 0x8250df,
                users: seed_users([
                    0x116329, 0xb84a00, 0xbd3888, 0x8c680c, 0x0550ae, 0x7f4edb, 0xd40034,
                ]),
            },
            Self::GruvboxDark => Palette {
                bg: 0x282828,
                title: 0x1d2021,
                panel: 0x242424,
                raised: 0x32302f,
                line: 0x504945,
                hover: 0x665c54,
                text: 0xebdbb2,
                secondary: 0xd5c4a1,
                muted: 0xaea08d,
                online: 0xb8bb26,
                error: 0xfc7c6d,
                mine: 0xfabd2f,
                note: 0xfea35c,
                ink: 0x1d2021,
                highlight: 0x3c3836,
                selected: 0x83a598,
                users: seed_users([
                    0x74c888, 0xf09008, 0xd090a8, 0xb8bb26, 0x88a99c, 0xdce448, 0xfc7c6d,
                ]),
            },
            Self::Nord => Palette {
                bg: 0x2e3440,
                title: 0x2e3440,
                panel: 0x3b4252,
                raised: 0x3b4252,
                line: 0x434c5e,
                hover: 0x4c566a,
                text: 0xeceff4,
                secondary: 0xd8dee9,
                muted: 0xaab4c5,
                online: 0xa3be8c,
                error: 0xdba5aa,
                mine: 0x88c0d0,
                note: 0xebcb8b,
                ink: 0x2e3440,
                highlight: 0x39465a,
                selected: 0xb48ead,
                users: seed_users([
                    0x08ccb0, 0xf4a058, 0xd0a0ec, 0xa3be8c, 0xc4ccfc, 0xebcb8b, 0xdba5aa,
                ]),
            },
            Self::OneDark => Palette {
                bg: 0x282c34,
                title: 0x21252b,
                panel: 0x21252b,
                raised: 0x2c313a,
                line: 0x3e4451,
                hover: 0x4b5263,
                text: 0xc8ccd4,
                secondary: 0xabb2bf,
                muted: 0x9ea3ae,
                online: 0x98c379,
                error: 0xe6888f,
                mine: 0x61afef,
                note: 0xe5c07b,
                ink: 0x21252b,
                highlight: 0x303a49,
                selected: 0xc678dd,
                users: seed_users([
                    0x54b8b4, 0xcc9c60, 0xcd8ae1, 0x98c379, 0x68d4fc, 0xe5c07b, 0xe6888f,
                ]),
            },
            Self::SolarizedDark => Palette {
                bg: 0x002b36,
                title: 0x00212b,
                panel: 0x002630,
                raised: 0x073642,
                line: 0x174957,
                hover: 0x586e75,
                text: 0xeee8d5,
                secondary: 0xb5c1bd,
                muted: 0x93a3a8,
                online: 0x97a826,
                error: 0xea8280,
                mine: 0x5aa7dd,
                note: 0xe6b450,
                ink: 0x002b36,
                highlight: 0x083c4b,
                selected: 0xd33682,
                users: seed_users([
                    0x4aafa7, 0xf0a464, 0xe47cc4, 0x80b030, 0xac98d8, 0xc09b26, 0xea8280,
                ]),
            },
            Self::SolarizedLight => Palette {
                bg: 0xfdf6e3,
                title: 0xeee8d5,
                panel: 0xeee8d5,
                raised: 0xfdf6e3,
                line: 0xd6d1bf,
                hover: 0x93a1a1,
                text: 0x073642,
                secondary: 0x39535b,
                muted: 0x576a71,
                online: 0x5e6d00,
                error: 0xc22c29,
                mine: 0x1d6ba2,
                note: 0x996a00,
                ink: 0xfdf6e3,
                highlight: 0xe1e8da,
                selected: 0xd33682,
                users: seed_users([
                    0x1e726c, 0x903814, 0xb82f71, 0x407010, 0x7058a4, 0x816100, 0xc22c29,
                ]),
            },
            Self::TokyoNight => Palette {
                bg: 0x1a1b26,
                title: 0x15161e,
                panel: 0x16161e,
                raised: 0x24283b,
                line: 0x292e42,
                hover: 0x414868,
                text: 0xc0caf5,
                secondary: 0xa9b1d6,
                muted: 0x9a9db2,
                online: 0x9ece6a,
                error: 0xf7768e,
                mine: 0x7aa2f7,
                note: 0xe0af68,
                ink: 0x15161e,
                highlight: 0x283457,
                selected: 0xbb9af7,
                users: seed_users([
                    0x7dcfff, 0xff9e64, 0xbb9af7, 0x9ece6a, 0x73daca, 0xc0ac6c, 0xf7768e,
                ]),
            },
            Self::VsCodeDarkModern => Palette {
                bg: 0x1f1f1f,
                title: 0x181818,
                panel: 0x181818,
                raised: 0x252526,
                line: 0x2b2b2b,
                hover: 0x454545,
                text: 0xcccccc,
                secondary: 0xbbbbbb,
                muted: 0x9f9f9f,
                online: 0x89d185,
                error: 0xfa7771,
                mine: 0x4fc1ff,
                note: 0xffcc66,
                ink: 0x181818,
                highlight: 0x203851,
                selected: 0xc586c0,
                users: seed_users([
                    0x4ec9b0, 0xbc9c74, 0xc78bc3, 0xb5cea8, 0x849ce4, 0xf4e0a8, 0xf48771,
                ]),
            },
            Self::VsCodeLightModern => Palette {
                bg: 0xffffff,
                title: 0xf8f8f8,
                panel: 0xf8f8f8,
                raised: 0xffffff,
                line: 0xe5e5e5,
                hover: 0xcecece,
                text: 0x3b3b3b,
                secondary: 0x505050,
                muted: 0x616161,
                online: 0x327b2e,
                error: 0xc13d3d,
                mine: 0x005fb8,
                note: 0xa66a00,
                ink: 0xffffff,
                highlight: 0xe8f0fa,
                selected: 0xaf00db,
                users: seed_users([
                    0x23758d, 0xa31515, 0xaf00db, 0x007f00, 0x0000ff, 0x795e26, 0xcb3131,
                ]),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::spread::{contrast, distance, luminance};
    use super::{Appearance, PICKED_USER_COLORS, ThemeMode};

    #[test]
    fn menu_lists_every_theme_once_with_fleetop_first() {
        let names = Appearance::ALL.map(Appearance::name);
        // Serde requires the catch-all variant to be last.
        assert_eq!(names.len(), Appearance::FleetopDark as usize + 1);
        assert_eq!(&names[..2], &["Fleetop Dark", "Fleetop Light"]);
        assert!(names[2..].windows(2).all(|pair| pair[0] < pair[1]));
        for (i, theme) in Appearance::ALL.iter().enumerate() {
            assert!(!Appearance::ALL[..i].contains(theme), "duplicate {theme:?}");
        }
    }

    #[test]
    fn widget_mode_matches_the_palette() {
        for theme in Appearance::ALL {
            let p = theme.palette();
            assert_eq!(
                theme.mode() == ThemeMode::Light,
                luminance(p.bg) > luminance(p.text),
                "{theme:?}"
            );
        }
    }

    #[test]
    fn text_meets_wcag_aa_on_each_surface() {
        for theme in Appearance::ALL {
            let p = theme.palette();
            let check = |fg, bg| {
                let ratio = contrast(fg, bg);
                assert!(ratio >= 4.5, "{theme:?}: #{fg:06x} on #{bg:06x}: {ratio}");
            };
            for surface in [p.bg, p.title, p.panel, p.raised, p.highlight] {
                for color in [p.text, p.secondary, p.muted, p.error, p.mine]
                    .into_iter()
                    .chain(p.users)
                {
                    check(color, surface);
                }
            }
            check(p.ink, p.mine);
        }
    }

    #[test]
    fn every_user_color_is_unique_and_hand_picked_ones_stay_apart() {
        for theme in Appearance::ALL {
            let p = theme.palette();
            for (i, color) in p.users.iter().enumerate() {
                assert!(
                    !p.users[..i].contains(color) && *color != p.mine,
                    "{theme:?}: #{color:06x} is taken"
                );
            }
            let picked = &p.users[..PICKED_USER_COLORS];
            for (i, &a) in picked.iter().enumerate() {
                for &b in picked[..i].iter().chain([&p.mine]) {
                    let gap = distance(a, b);
                    assert!(gap >= 0.08, "{theme:?}: #{a:06x} vs #{b:06x}: {gap}");
                }
            }
        }
    }
}
