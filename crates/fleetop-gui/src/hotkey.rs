use global_hotkey::hotkey::{HotKey, Modifiers};
use gpui_kit::Keystroke;
use serde::{Deserialize, Serialize};

/// The saved show/hide shortcut. A missing value means Alt+F; `null` means disabled.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Binding(Option<String>);

impl Default for Binding {
    fn default() -> Self {
        Self(Some(DEFAULT.into()))
    }
}

impl std::ops::Deref for Binding {
    type Target = Option<String>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for Binding {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

pub const DEFAULT: &str = "Alt+F";
const ALT: &str = if cfg!(target_os = "macos") {
    "Option"
} else {
    "Alt"
};
const PLATFORM: &str = if cfg!(target_os = "macos") {
    "Cmd"
} else {
    "Win"
};
/// US-layout shifted symbols and their base keys.
const SHIFTED: [(&str, &str); 21] = [
    ("!", "1"),
    ("@", "2"),
    ("#", "3"),
    ("$", "4"),
    ("%", "5"),
    ("^", "6"),
    ("&", "7"),
    ("*", "8"),
    ("(", "9"),
    (")", "0"),
    ("_", "-"),
    ("+", "="),
    ("{", "["),
    ("}", "]"),
    ("|", "\\"),
    (":", ";"),
    ("\"", "'"),
    ("<", ","),
    (">", "."),
    ("?", "/"),
    ("~", "`"),
];

pub struct Registration {
    /// `Ok(None)` in the UI harness, which must not take the user's shortcut.
    manager: Result<Option<global_hotkey::GlobalHotKeyManager>, String>,
    wanted: Option<String>,
    active: Option<HotKey>,
    pub error: Option<String>,
}

impl Registration {
    /// Must run on the main thread: the OS delivers hotkeys to its event loop.
    pub fn new() -> Self {
        let manager = if crate::UI_SMOKE.get().is_some() {
            Ok(None)
        } else if cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some() {
            Err("Global shortcuts are unavailable on Wayland".into())
        } else {
            global_hotkey::GlobalHotKeyManager::new()
                .map(Some)
                .map_err(|e| {
                    eprintln!("Cannot initialize global shortcuts: {e}");
                    "Global shortcuts are unavailable. Try restarting Fleetop.".into()
                })
        };
        Self {
            manager,
            wanted: None,
            active: None,
            error: None,
        }
    }

    pub fn active(&self) -> bool {
        self.active.is_some()
    }

    pub fn modifiers(&self) -> Modifiers {
        self.active.map(|hotkey| hotkey.mods).unwrap_or_default()
    }

    /// Whether this session can register shortcuts at all.
    pub fn available(&self) -> bool {
        matches!(self.manager, Ok(Some(_)))
    }

    /// Returns whether the shortcut changed, which drops the release of a held one.
    pub fn set(&mut self, text: Option<&str>) -> bool {
        if self.wanted.as_deref() == text {
            return false;
        }
        self.wanted = text.map(Into::into);
        if let (Ok(Some(manager)), Some(active)) = (&self.manager, self.active.take()) {
            let _ = manager.unregister(active);
        }
        self.error = text.and_then(|text| self.register(text).err());
        true
    }

    fn register(&mut self, text: &str) -> Result<(), String> {
        let hotkey = parse(text).map_err(String::from)?;
        let Some(manager) = self.manager.as_ref().map_err(Clone::clone)? else {
            return Ok(());
        };
        match manager.register(hotkey) {
            Ok(()) => {
                self.active = Some(hotkey);
                Ok(())
            }
            Err(global_hotkey::Error::AlreadyRegistered(_)) => {
                Err(format!("{text} is already used by another app"))
            }
            Err(e) => {
                eprintln!("Cannot register {text}: {e}");
                Err(format!("Could not enable {text}. Try another shortcut."))
            }
        }
    }
}

/// Explains Hold to peek, and how to keep a peek with `shortcut`.
pub fn peek_hint(shortcut: Option<&str>) -> String {
    let mut hint = String::from("Hold to peek shows Fleetop only while you hold the shortcut.");
    if let Some((modifiers, key)) = shortcut.and_then(|text| text.rsplit_once('+')) {
        hint.push_str(&format!(
            " To keep it, release {key} and tap it again while holding {modifiers}."
        ));
    }
    hint
}

/// Turns a recorded keystroke into the stored shortcut text.
/// `Ok(None)` means only modifiers are held so far.
pub fn record(stroke: &Keystroke) -> Result<Option<String>, &'static str> {
    let key = stroke.key.as_str();
    if matches!(
        key,
        "shift" | "control" | "ctrl" | "alt" | "platform" | "cmd" | "super" | "win" | "fn"
    ) {
        return Ok(None);
    }
    // GPUI folds Shift into the symbol on Windows; hotkeys need the base key.
    let (key, shift) = SHIFTED
        .iter()
        .find(|(symbol, _)| *symbol == key)
        .map_or((key, stroke.modifiers.shift), |&(_, base)| (base, true));
    let m = stroke.modifiers;
    let mut text = String::new();
    for (held, name) in [
        (m.control, "Ctrl"),
        (m.alt, ALT),
        (shift, "Shift"),
        (m.platform, PLATFORM),
    ] {
        if held {
            text.push_str(name);
            text.push('+');
        }
    }
    let main: String = match key {
        "pageup" => "PageUp".into(),
        "pagedown" => "PageDown".into(),
        _ => {
            let mut chars = key.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect())
                .unwrap_or_default()
        }
    };
    text.push_str(&main);
    parse(&text)?;
    Ok(Some(text))
}

/// Reads stored shortcut text, which may also be edited by hand.
pub fn parse(text: &str) -> Result<HotKey, &'static str> {
    let tokens: Vec<_> = text
        .split('+')
        .map(|token| match token.trim() {
            win if win.eq_ignore_ascii_case("win") => "Super",
            token => token,
        })
        .collect();
    let hotkey: HotKey = tokens.join("+").parse().map_err(|_| "Unsupported key")?;
    if hotkey.mods.is_empty() {
        return Err("Add Ctrl, Alt, Shift or Win");
    }
    Ok(hotkey)
}

#[cfg(test)]
mod tests {
    use super::*;
    use global_hotkey::hotkey::Code;

    fn stroke(text: &'static str) -> Keystroke {
        Keystroke::parse(text).unwrap()
    }

    #[test]
    fn recorded_combos_round_trip_to_the_registered_hotkey() {
        for (pressed, text, mods, key) in [
            ("alt-f", format!("{ALT}+F"), Modifiers::ALT, Code::KeyF),
            (
                "ctrl-shift-f5",
                "Ctrl+Shift+F5".into(),
                Modifiers::CONTROL | Modifiers::SHIFT,
                Code::F5,
            ),
            (
                "ctrl-alt-pageup",
                format!("Ctrl+{ALT}+PageUp"),
                Modifiers::CONTROL | Modifiers::ALT,
                Code::PageUp,
            ),
            (
                "shift-space",
                "Shift+Space".into(),
                Modifiers::SHIFT,
                Code::Space,
            ),
            (
                "ctrl-+",
                "Ctrl+Shift+=".into(),
                Modifiers::CONTROL | Modifiers::SHIFT,
                Code::Equal,
            ),
        ] {
            assert_eq!(
                record(&stroke(pressed)),
                Ok(Some(text.clone())),
                "{pressed}"
            );
            let hotkey = parse(&text).unwrap();
            assert_eq!((hotkey.mods, hotkey.key), (mods, key), "{text}");
        }
    }

    #[test]
    fn the_peek_hint_names_the_keys_of_the_shortcut() {
        assert!(
            peek_hint(Some("Ctrl+Shift+F5"))
                .ends_with(" To keep it, release F5 and tap it again while holding Ctrl+Shift.")
        );
        assert!(peek_hint(None).ends_with("hold the shortcut."));
    }

    #[test]
    fn a_shortcut_needs_a_modifier_and_a_main_key() {
        assert!(record(&stroke("f")).is_err());
        assert!(parse("F").is_err());
        assert_eq!(record(&stroke("alt-alt")), Ok(None));
        assert!(parse("Alt+").is_err());
        assert!(parse("Alt+Nope").is_err());
    }
}
