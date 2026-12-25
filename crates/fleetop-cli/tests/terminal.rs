#[allow(
    dead_code,
    reason = "Each integration test binary uses a subset of the shared fixtures"
)]
mod support;
use std::process::Output;
use support::{Home, command};

fn run(args: &[&str]) -> Output {
    inventory(Home::new().path(), args)
}

fn inventory(root: &std::path::Path, args: &[&str]) -> Output {
    command(env!("CARGO_BIN_EXE_fleetop"))
        .env("FLEETOP_HOME", root)
        .env("PATH", root)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn offline_edits_validate_the_whole_batch_and_preserve_original_slots() {
    use std::fs;
    let root = Home::new();
    let home = root.path();
    fs::create_dir(home.join(".ssh")).unwrap();
    fs::write(home.join(".ssh/config"), "Host a b c").unwrap();
    fs::create_dir(home.join("Fleetop")).unwrap();
    let layout = home.join("Fleetop/layout.json");
    let original = serde_json::json!({
        "groups":[{"name":"Lab","aliases":["c","a","b"]},{"name":"Hosts","aliases":[]}],
        "theme":"nord",
        "window_origin":{"x":42,"y":10}, "collapsed":["Lab"], "future":[true,null],
        "ignored":{"a":[{"id":"x","user":"lee","program":"Xorg","command_hash":vec![0;32]}]},
        "notes":{"a":{"text":"hello","updated":123}}
    });
    fs::write(&layout, original.to_string()).unwrap();
    let query = |args: &[&str], code| {
        let out = inventory(home, args);
        assert_eq!(out.status.code(), Some(code), "{out:?}");
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()["data"].clone()
    };
    let bad = inventory(home, &["pin", "a", "x", "y"]);
    assert_eq!(bad.status.code(), Some(2));
    let stderr = String::from_utf8(bad.stderr).unwrap();
    assert!(stderr.contains("alias: x") && stderr.contains("alias: y"));
    assert_eq!(fs::read_to_string(&layout).unwrap(), original.to_string());
    assert_eq!(
        query(&["hosts", "--pinned", "--json"], 0),
        serde_json::json!([])
    );
    query(&["rename", "a", "Training", "--json"], 0);
    query(&["pin", "a", "b", "--json"], 0);
    let rows = query(&["hosts", "--group", "Lab", "--pinned", "--json"], 0);
    assert_eq!(rows.as_array().unwrap().len(), 2);
    assert_eq!(rows[0]["display_name"], "Training");
    query(&["unpin", "a", "b", "--json"], 0);
    query(&["rename", "a", "--clear", "--json"], 0);
    let rows = query(&["hosts", "--json"], 0);
    assert_eq!(rows[0]["display_name"], "a");
    assert_eq!(rows[0]["pinned"], false);
    let settings: serde_json::Value = serde_json::from_slice(&fs::read(&layout).unwrap()).unwrap();
    for (key, value) in original.as_object().unwrap() {
        assert_eq!(settings[key], *value, "lost {key}");
    }
    fs::write(&layout, "{broken").unwrap();
    assert_eq!(inventory(home, &["hide", "a"]).status.code(), Some(1));
    assert_eq!(fs::read_to_string(&layout).unwrap(), "{broken");
    assert!(
        fleetop_core::daemon::Client::connect_isolated(home)
            .unwrap()
            .is_none()
    );
}

#[cfg(windows)]
#[test]
fn denied_replacement_leaves_the_previous_settings_intact() {
    use std::{fs, os::windows::fs::OpenOptionsExt};
    let root = Home::new();
    let home = root.path();
    fs::create_dir(home.join(".ssh")).unwrap();
    fs::write(home.join(".ssh/config"), "Host lab").unwrap();
    fs::create_dir(home.join("Fleetop")).unwrap();
    let path = home.join("Fleetop/layout.json");
    let original = r#"{"hidden":["lab"]}"#;
    fs::write(&path, original).unwrap();
    let _reader = fs::File::options()
        .read(true)
        .share_mode(1)
        .open(&path)
        .unwrap();
    assert_eq!(inventory(home, &["unhide", "lab"]).status.code(), Some(1));
    assert_eq!(fs::read_to_string(path).unwrap(), original);
}

#[test]
fn hosts_reads_current_configuration_without_ssh_or_a_display() {
    use serde_json::{Value, json};
    use std::fs;
    let root = Home::new();
    let home = root.path();
    let source = home.join("ssh.rs");
    fs::write(
        &source,
        r#"#![windows_subsystem = "windows"]
        fn main() {
            let root = std::env::var_os("FLEETOP_HOME").unwrap();
            std::fs::write(std::path::Path::new(&root).join("ssh-started"), "").unwrap();
        }"#,
    )
    .unwrap();
    assert!(
        command("rustc")
            .arg(source)
            .arg("--out-dir")
            .arg(home)
            .status()
            .unwrap()
            .success()
    );
    fs::create_dir_all(home.join(".ssh/conf")).unwrap();
    fs::create_dir(home.join("system")).unwrap();
    fs::write(home.join(".ssh/config"), "Include conf/*\nHost !no gpu? *").unwrap();
    fs::write(
        home.join(".ssh/conf/lab"),
        "Include nested\nHost a b\n HostName same",
    )
    .unwrap();
    fs::write(home.join(".ssh/nested"), "Host a").unwrap();
    fs::write(home.join("system/ssh_config"), "Host a c").unwrap();
    let query = || {
        let output = inventory(home, &["hosts", "--json"]);
        assert!(output.status.success(), "{:?}", output);
        assert!(output.stderr.is_empty());
        let v: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(v["command"], "hosts");
        assert_eq!(v["status"], "success");
        assert_eq!(v["errors"], json!([]));
        assert_eq!(v.as_object().unwrap().len(), 5);
        let timestamp = v["timestamp"].as_str().unwrap();
        assert!(timestamp.ends_with('Z'));
        time::OffsetDateTime::parse(timestamp, &time::format_description::well_known::Rfc3339)
            .unwrap();
        v["data"].clone()
    };
    assert_eq!(
        query(),
        json!([
            {"alias":"a","display_name":"a","group":"Hosts","pinned":false,"hidden":false},
            {"alias":"b","display_name":"b","group":"Hosts","pinned":false,"hidden":false},
            {"alias":"c","display_name":"c","group":"Hosts","pinned":false,"hidden":false}
        ])
    );
    fs::create_dir(home.join("Fleetop")).unwrap();
    fs::write(home.join("Fleetop/layout.json"), r#"{"theme":"nord","groups":[{"name":"Lab","aliases":["a"]}],"pins":["a"],"names":{"a":"Training"},"hidden":["a"]}"#).unwrap();
    fs::write(home.join(".ssh/nested"), "Host new").unwrap();
    let rows = query();
    assert!(!home.join("ssh-started").exists());
    assert_eq!(rows[0]["alias"], "new");
    assert_eq!(
        rows[1],
        json!({"alias":"a","display_name":"Training","group":"Lab","pinned":true,"hidden":true})
    );
}

#[test]
fn corrupt_or_unreadable_settings_are_runtime_errors() {
    let root = Home::new();
    let path = root.path().join("Fleetop/layout.json");
    std::fs::create_dir_all(&path).unwrap();
    let output = inventory(root.path(), &["hosts"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("Cannot load settings")
    );
    std::fs::remove_dir(&path).unwrap();
    for invalid in ["{broken", "[]", r#"{"hidden":false}"#] {
        std::fs::write(&path, invalid).unwrap();
        let output = inventory(root.path(), &["hosts", "--json"]);
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stderr.is_empty());
        let response: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(response["errors"][0]["code"], "settings_read");
        assert_eq!(response["status"], "error");
        assert!(response["data"].is_null());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), invalid);
    }
}

#[test]
fn help_explains_persistent_effects_after_options() {
    for (args, note) in [
        (&["hide", "--help"][..], "permanently"),
        (&["group", "remove", "--help"], "waiting alerts"),
        (&["update", "--help"], "starts monitoring"),
        (&["ignore", "--help"], "Starts monitoring"),
        (&["unignore", "--help"], "Does not start monitoring"),
        (&["pin", "--help"], "without starting monitoring"),
        (&["note", "set", "--help"], "does not start monitoring"),
    ] {
        let out = run(args);
        let text = String::from_utf8(out.stdout).unwrap();
        let notes = text
            .split_once("Options:")
            .unwrap()
            .1
            .split_once("Examples:")
            .unwrap()
            .0;
        assert!(notes.contains(note), "{text}");
    }
}

#[test]
fn hosts_help_scopes_and_validation() {
    let help = run(&["hosts", "--help"]);
    assert!(help.status.success());
    assert_eq!(help.stdout, run(&["hosts", "-h"]).stdout);
    let text = String::from_utf8(help.stdout).unwrap();
    for option in [
        "--group",
        "--search",
        "--pinned",
        "--require-match",
        "--wide",
        "--no-color",
        "--json",
        "Examples:",
    ] {
        assert!(text.contains(option));
    }
    let root = Home::new();
    let home = root.path();
    std::fs::create_dir(home.join(".ssh")).unwrap();
    std::fs::write(home.join(".ssh/config"), "Host a b c").unwrap();
    std::fs::create_dir(home.join("Fleetop")).unwrap();
    std::fs::write(home.join("Fleetop/layout.json"), r#"{"groups":[{"name":"Lab","aliases":["a","b"]}],"names":{"a":"Studio","b":"Studio"},"pins":["a","c"],"hidden":["a"]}"#).unwrap();
    let query = |args: &[&str], code: i32| {
        let out = inventory(home, args);
        assert_eq!(out.status.code(), Some(code), "{:?}", out);
        assert!(out.stderr.is_empty());
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    let result = query(
        &[
            "--json", "hosts", "--group", "Hosts", "--group", "Lab", "--pinned", "--search", "STud",
        ],
        0,
    );
    assert_eq!(result["data"].as_array().unwrap().len(), 1);
    assert_eq!(result["data"][0]["alias"], "a");
    let bad = query(
        &[
            "hosts", "oops", "missing", "--group", "bad", "--search", "--bogus", "--json",
        ],
        2,
    );
    for flag in ["--vendor", "--model", "--state", "--user", "--bogus"] {
        let unsupported = query(&["hosts", flag, "ghost", "--json"], 2);
        let errors = &unsupported["errors"];
        assert_eq!(errors[0]["message"], format!("Unknown option: {flag}"));
        assert_eq!(errors[1]["code"], "unknown_alias");
        assert_eq!(errors[1]["alias"], "ghost");
    }
    let unsupported = query(&["hosts", "--vendor", "--json"], 2);
    assert_eq!(
        unsupported["errors"][0]["message"],
        "Unknown option: --vendor"
    );
    let missing = query(&["hosts", "--group", "--json", "Lab"], 2);
    assert_eq!(missing["errors"].as_array().unwrap().len(), 2);
    let errors = bad["errors"].to_string();
    for item in ["oops", "missing", "bad", "--group", "--search", "--bogus"] {
        assert!(errors.contains(item), "{errors}");
    }
    assert_eq!(
        query(&["hosts", "c", "--search", "absent", "--json"], 0)["data"],
        serde_json::json!([])
    );
    assert_eq!(
        query(
            &[
                "hosts",
                "c",
                "--search",
                "absent",
                "--require-match",
                "--json"
            ],
            5
        )["data"],
        serde_json::json!([])
    );
}

#[test]
fn redirected_tables_are_plain_and_wide_preserves_long_values() {
    let root = Home::new();
    let home = root.path();
    let table = |args: &[&str]| {
        let out = inventory(home, args);
        assert!(out.status.success());
        assert!(out.stderr.is_empty());
        String::from_utf8(out.stdout).unwrap()
    };
    assert_eq!(table(&["hosts"]), "No matching servers.\n");
    std::fs::create_dir(home.join(".ssh")).unwrap();
    let long = "lab".repeat(35);
    std::fs::write(home.join(".ssh/config"), format!("Host a {long}")).unwrap();
    let compact = table(&["hosts"]);
    assert_eq!(compact, table(&["hosts", "--no-color"]));
    assert!(compact.lines().all(|line| line.chars().count() <= 80));
    assert!(!compact.contains(['|', '\x1b']));
    let wide = table(&["hosts", "--wide"]);
    assert!(wide.contains(&long));
    assert_eq!(
        wide.lines()
            .nth(1)
            .unwrap()
            .split_whitespace()
            .collect::<Vec<_>>(),
        ["a", "a", "Hosts", "no", "no"]
    );
}

#[test]
fn interactive_queries_require_a_terminal_before_starting_monitoring() {
    for cmd in ["tui", "status", "inspect", "devices", "free", "ps"] {
        let help = run(&[cmd, "--help"]);
        assert!(help.status.success(), "{cmd}: {help:?}");
        let guide = String::from_utf8_lossy(&help.stdout);
        assert!(guide.contains("tui"));
        if cmd == "tui" {
            assert!(
                guide.contains("Overview")
                    && guide.contains("Ctrl+P")
                    && !guide.contains("--count N")
            );
        }
        let root = Home::new();
        let home = root.path();
        std::fs::create_dir(home.join(".ssh")).unwrap();
        std::fs::write(home.join(".ssh/config"), "Host train").unwrap();
        let args = if cmd == "tui" {
            vec![cmd]
        } else {
            vec![cmd, "train", "--tui"]
        };
        let out = inventory(home, &args);
        assert_eq!(out.status.code(), Some(2), "{out:?}");
        assert!(out.stdout.is_empty());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("interactive terminal"),
            "{out:?}"
        );
    }
    for flag in ["--watch", "--json"] {
        let out = run(&["free", "--tui", flag]);
        assert_eq!(out.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&[out.stderr, out.stdout].concat()).contains("combine"));
    }
}

#[test]
fn help_command_describes_its_own_usage() {
    assert_eq!(run(&["help"]).stdout, run(&[]).stdout);
    let long = run(&["help", "--help"]);
    let short = run(&["help", "-h"]);
    assert!(long.status.success() && short.status.success());
    assert_eq!(long.stdout, short.stdout);
    let text = String::from_utf8(long.stdout).unwrap();
    for entry in ["Usage: fleetop help", "Options:", "Examples:"] {
        assert!(text.contains(entry), "missing {entry}");
    }
}

#[test]
fn invalid_input_reports_every_problem_even_with_a_global_flag() {
    let result = run(&["--version", "bogus", "--wrong", "--other"]);
    assert_eq!(result.status.code(), Some(2));
    assert!(result.stdout.is_empty());
    let errors = String::from_utf8(result.stderr).unwrap();
    for arg in ["bogus", "--wrong", "--other"] {
        assert!(errors.contains(arg), "{errors}");
    }
}

#[test]
fn version_matches_the_workspace_release() {
    for flag in ["-V", "--version"] {
        let version = run(&[flag]);
        assert!(version.status.success());
        assert!(version.stderr.is_empty());
        assert_eq!(
            version.stdout,
            concat!("fleetop ", env!("CARGO_PKG_VERSION"), "\n").as_bytes()
        );
    }
}

#[test]
fn no_arguments_and_both_help_flags_show_the_same_terminal_guide() {
    let guide = run(&[]);
    assert!(guide.status.success());
    assert!(guide.stderr.is_empty());
    let text = std::str::from_utf8(&guide.stdout).unwrap();
    for entry in [
        "Usage: fleetop",
        "Commands:",
        "Global options:",
        "--version",
        "fleetop <command> --help",
    ] {
        assert!(text.contains(entry), "missing {entry}");
    }
    for flag in ["-h", "--help"] {
        let help = run(&[flag]);
        assert!(help.status.success());
        assert!(help.stderr.is_empty());
        assert_eq!(help.stdout, guide.stdout);
    }
}
