use fleetop_core::daemon::Client;
pub use fleetop_core::daemon::shortcut::{DEFAULT, parse};
use global_hotkey::hotkey::Modifiers;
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

#[derive(Default)]
pub struct Registration {
    recording: Option<Client>,
    modifiers: Modifiers,
    pub error: Option<String>,
}

impl Registration {
    pub fn modifiers(&self) -> Modifiers {
        self.modifiers
    }

    pub fn available(&self) -> bool {
        self.error.is_none()
    }

    pub fn sync(&mut self, binding: Option<&str>, recording: bool) {
        self.modifiers = binding
            .and_then(|text| parse(text).ok())
            .map(|key| key.mods)
            .unwrap_or_default();
        let mut sync = || -> std::io::Result<Option<String>> {
            let mut client = match self.recording.take() {
                Some(client) => client,
                None => Client::connect()?.ok_or_else(|| std::io::Error::other("Disconnected"))?,
            };
            let error = client.record_shortcut(recording)?;
            if recording {
                self.recording = Some(client);
            }
            Ok(error)
        };
        self.error = sync()
            .unwrap_or_else(|_| Some("Cannot connect to Fleetop to enable shortcuts.".into()));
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
