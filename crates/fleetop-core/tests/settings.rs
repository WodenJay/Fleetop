use fleetop_core::settings::{self, Organization};
use serde_json::json;
use std::fs;

#[cfg(windows)]
#[test]
fn denied_replacement_leaves_the_previous_settings_intact() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("layout.json");
    let original = r#"{"hidden":["lab"]}"#;
    fs::write(&path, original).unwrap();
    let _reader = fs::File::options()
        .read(true)
        .share_mode(1)
        .open(&path)
        .unwrap();
    let aliases = ["lab".into()];
    let result = settings::edit(&path, &aliases, &aliases, |settings, alias| {
        settings.hidden.remove(alias);
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
}

#[test]
fn offline_edits_preserve_desktop_fields_and_reject_invalid_batches() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("layout.json");
    let original = json!({
        "theme": "nord", "window_origin": {"x":42, "y":10}, "collapsed":["Lab"],
        "ignored":{"lab":[{"program":"Xorg"}]}, "future": [true, null],
        "notes":{"lab":{"text":"hello", "updated":123}}
    });
    fs::write(&path, original.to_string()).unwrap();
    let aliases = ["lab".into(), "desk".into()];
    let hide = |targets: &[String]| {
        settings::edit(&path, &aliases, targets, |settings, alias| {
            settings.hidden.insert(alias.into());
            Ok(())
        })
    };
    let invalid = hide(&["lab".into(), "missing".into()]).unwrap_err();
    assert!(invalid.to_string().contains("missing"));
    assert_eq!(fs::read_to_string(&path).unwrap(), original.to_string());
    hide(&aliases).unwrap();
    let saved: serde_json::Value = settings::load(&path).unwrap();
    for (key, value) in original.as_object().unwrap() {
        assert_eq!(saved[key], *value);
    }
    let loaded: Organization = settings::load(&path).unwrap();
    assert!(aliases.iter().all(|a| loaded.hidden.contains(a)));
    fs::write(&path, b"{broken").unwrap();
    assert!(hide(&aliases).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"{broken");
}
