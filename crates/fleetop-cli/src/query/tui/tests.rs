use super::*;
use ratatui::{Terminal, backend::TestBackend};
use serde_json::json;

fn mixed() -> Status {
    let mut servers = vec![];
    let mut data = json!({});
    for (alias, count) in [("train", 8), ("eval", 4)] {
        let mut devices = vec![];
        let mut details = vec![];
        for id in 0..count {
            devices.push(json!({"vendor":"nvidia","id":id.to_string(),"model":"H100",
                "occupancy":match id {0=>"unknown",1=>"taken",_=>"free"},"mine":id==1,
                "memory":{"used_mib":1024,"total_mib":8192}}));
            details.push(json!({"processes_complete":id!=0,"users_complete":id!=0,
                "users":if id==1 {json!({"lee":{"memory_complete":true,"memory_mib":1024}})} else {json!({})},
                "ignored_process_count":0,"diagnostics":[]}));
        }
        data[alias] =
            json!({"qualified":false,"ssh_user":"lee","diagnostics":[],"details":details});
        servers.push(
            json!({"alias":alias,"state":"online","stale":false,"memory":{},
            "devices":devices,"diagnostics":[],"retries_exhausted":false}),
        );
    }
    serde_json::from_value(json!({"servers":servers,"device_data":data,"has_free_evidence":true,
        "removed":[],"summary":{"online":2,"vendors":{"nvidia":{"total":12,"mine":2,"free":8}},"unreachable":0},"groups":{},"users":{}})).unwrap()
}

fn screen(app: &mut App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|f| app.draw(f)).unwrap();
    terminal
        .backend()
        .buffer()
        .content
        .chunks(width.into())
        .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn mixed_cards_place_four_beside_eight_and_wrap_without_dropping_devices() {
    let mut app = App {
        status: Some(mixed()),
        ..Default::default()
    };
    let wide = screen(&mut app, 132, 26);
    assert!(
        wide.lines()
            .any(|l| l.contains("train") && l.contains("eval")),
        "{wide}"
    );
    assert!(
        wide.lines()
            .any(|l| l.matches(" 3 ").count() == 2 && l.contains(" 7 ")),
        "{wide}"
    );
    assert!(
        wide.contains("You") && wide.contains("unknown") && wide.contains("8/12 free"),
        "{wide}"
    );
    let narrow = screen(&mut app, 42, 32);
    assert!(
        narrow
            .lines()
            .any(|l| l.contains(" 7 ") && !l.contains(" 3 ")),
        "{narrow}"
    );
}

#[test]
fn overview_and_split_inspection_keep_the_original_target_on_return() {
    let mut app = App {
        status: Some(mixed()),
        ..Default::default()
    };
    screen(&mut app, 132, 24);
    app.press(KeyCode::Down);
    app.press(KeyCode::Tab);
    let overview = screen(&mut app, 132, 24);
    assert!(
        overview.contains("Hosts · 2 hosts · 8/12 free · 2 yours") && overview.contains("? ◆ ○"),
        "{overview}"
    );
    app.press(KeyCode::Enter);
    let split = screen(&mut app, 132, 24);
    assert!(
        split.contains("Inspect · eval") && split.contains("train"),
        "{split}"
    );
    app.press(KeyCode::Up);
    assert!(screen(&mut app, 132, 24).contains("Inspect · train"));
    app.press(KeyCode::Esc);
    assert!(screen(&mut app, 132, 24).contains("▶eval"));
}

#[test]
fn live_table_sort_and_header_click_keep_device_identity() {
    let mut app = App {
        view: View::Devices,
        status: Some(mixed()),
        ..Default::default()
    };
    let frame = screen(&mut app, 110, 25);
    assert!(
        frame.contains("NVIDIA 7") && frame.contains("H100"),
        "{frame}"
    );
    app.press(KeyCode::Down);
    let selected = app.selected.clone();
    let header = frame.lines().nth(3).unwrap();
    app.click(header.find("UTIL").unwrap() as u16, 3);
    app.status.as_mut().unwrap().servers[1].devices[3].utilization_percent = Some(98);
    let frame = screen(&mut app, 110, 25);
    assert!(frame.lines().nth(4).unwrap().contains("98%"), "{frame}");
    assert_eq!(app.selected, selected);
    app.press(KeyCode::Char('5'));
    assert_eq!(app.view, View::Ps);
}

#[test]
fn palette_previews_the_exact_batch_and_escape_cancels() {
    let mut app = App {
        status: Some(mixed()),
        ..Default::default()
    };
    screen(&mut app, 95, 24);
    app.press(KeyCode::Char(' '));
    app.press(KeyCode::Down);
    app.press(KeyCode::Char(' '));
    app.press(KeyCode::Char(':'));
    for c in "hide".chars() {
        app.press(KeyCode::Char(c));
    }
    let menu = screen(&mut app, 95, 24);
    assert!(menu.contains("fleetop hide eval train"), "{menu}");
    app.press(KeyCode::Enter);
    let review = screen(&mut app, 95, 24);
    assert!(
        review.contains("Confirm")
            && review.contains("fleetop hide eval train")
            && review.contains("waiting alerts"),
        "{review}"
    );
    app.press(KeyCode::Enter);
    assert!(app.pending.is_none());
    app.press(KeyCode::Esc);
    assert!(!screen(&mut app, 95, 24).contains("Confirm") && app.pending.is_none());
}

#[test]
fn filter_reset_and_hidden_preview_do_not_change_launch_conditions() {
    let mut app = App {
        status: Some(mixed()),
        inventory: vec!["train".into(), "eval".into()],
        ..Default::default()
    };
    app.org.hidden.insert("train".into());
    app.initial
        .edit(View::Free, "--model H100 --min-count 4")
        .unwrap();
    app.press(KeyCode::Char('4'));
    app.press(KeyCode::Char('R'));
    assert!(app.command(View::Free).contains("--min-count 4"));
    app.press(KeyCode::Char('h'));
    assert_eq!(app.subscription().aliases, ["train", "eval"]);
    app.press(KeyCode::Char('c'));
    assert!(app.subscription().aliases.is_empty());
    assert_eq!(app.command(View::Free), "fleetop free --tui");
    app.press(KeyCode::Char('R'));
    assert!(app.command(View::Free).contains("--model H100"));
}

#[test]
fn keyboard_and_hover_show_the_same_overview_reading_and_statistics() {
    let mut app = App {
        status: Some(mixed()),
        mono: true,
        ..Default::default()
    };
    app.press(KeyCode::Tab);
    let frame = screen(&mut app, 100, 24);
    let tip = "train · NVIDIA 0 H100";
    assert!(frame.contains(tip), "{frame}");
    app.point(3, 6, false);
    assert!(screen(&mut app, 100, 24).contains("train · NVIDIA 1 H100"));
    app.press(KeyCode::Char('t'));
    let stats = screen(&mut app, 100, 24);
    assert!(stats.contains("NVIDIA · 8/12 free · 2 yours"), "{stats}");
    app.press(KeyCode::Esc);
    let frame = screen(&mut app, 100, 24);
    app.click(
        frame.lines().nth(1).unwrap().find("Free").unwrap() as u16,
        1,
    );
    assert_eq!(app.view, View::Free);
}

#[test]
fn direct_inspect_keeps_following_its_alias_across_refreshes() {
    let mut app = App {
        selected: Some(Key::server("train")),
        ..Default::default()
    };
    app.filters.options.inspect = true;
    app.filters.options.fresh = true;
    app.inspect();
    assert!(app.detail_subscription("train").options.fresh);
    app.update(mixed(), std::time::Instant::now());
    screen(&mut app, 125, 30);
    app.update(mixed(), std::time::Instant::now());
    let frame = screen(&mut app, 125, 30);
    assert_eq!(app.selected, Some(Key::server("train")), "{frame}");
    assert!(frame.contains("$ fleetop inspect train --tui"));
    app.press(KeyCode::Esc);
    assert!(screen(&mut app, 125, 30).contains("▶train"));
}

#[test]
fn newly_sorted_rows_do_not_move_a_batch_under_the_cursor() {
    let mut app = App {
        view: View::Devices,
        status: Some(mixed()),
        ..Default::default()
    };
    screen(&mut app, 112, 24);
    app.sort_column("util");
    let before = screen(&mut app, 112, 24);
    app.press(KeyCode::Char(' '));
    app.status.as_mut().unwrap().servers[1].devices[3].utilization_percent = Some(97);
    let after = screen(&mut app, 112, 24);
    assert_eq!(
        before.lines().position(|l| l.contains("▶")),
        after.lines().position(|l| l.contains("▶")),
        "{after}"
    );
    assert!(after.contains("97%"));
    app.press(KeyCode::Char('x'));
    assert!(
        screen(&mut app, 112, 24)
            .lines()
            .nth(4)
            .unwrap()
            .contains("97%")
    );
}

#[test]
fn narrow_terminal_keeps_filters_and_far_columns_accessible() {
    let mut app = App {
        view: View::Free,
        status: Some(mixed()),
        ..Default::default()
    };
    app.filters
        .edit(View::Free, "--group Lab --model H100 --min-count 4")
        .unwrap();
    let frame = screen(&mut app, 42, 19);
    assert!(frame.contains("--min-count 4"), "{frame}");
    for _ in 0..5 {
        app.press(KeyCode::Right);
    }
    let frame = screen(&mut app, 42, 19);
    assert!(
        frame.contains("USER") && frame.contains("unknown"),
        "{frame}"
    );
}

#[test]
fn live_bars_ease_but_numbers_and_missing_readings_change_immediately() {
    let mut app = App {
        status: Some(mixed()),
        ..Default::default()
    };
    let mut next = mixed();
    next.servers[0].devices[0].memory.used_mib = Some(8192);
    next.servers[0].devices[1].memory.used_mib = None;
    let now = std::time::Instant::now();
    app.update(next, now);
    app.tick(now + Duration::from_millis(90));
    let mid = screen(&mut app, 130, 25);
    let row = mid.lines().find(|s| s.contains("8/8G")).unwrap();
    assert!(row.contains("███") && row.contains("░"), "{row}");
    assert!(mid.contains("—/8G"));
    app.tick(now + Duration::from_millis(300));
    let end = screen(&mut app, 130, 25);
    assert!(
        end.lines()
            .find(|s| s.contains("8/8G"))
            .unwrap()
            .matches('█')
            .count()
            > row.matches('█').count()
    );
}

#[test]
fn invisible_confirmation_cannot_apply_a_change() {
    let mut app = App {
        status: Some(mixed()),
        ..Default::default()
    };
    screen(&mut app, 90, 20);
    app.press(KeyCode::Char(':'));
    app.press(KeyCode::Enter);
    assert!(screen(&mut app, 90, 20).contains("Confirm"));
    screen(&mut app, 18, 6);
    app.press(KeyCode::Char('y'));
    assert!(app.pending.is_none());
}

#[test]
fn live_sort_keeps_the_focused_reading_in_place() {
    let mut app = App {
        view: View::Devices,
        status: Some(mixed()),
        ..Default::default()
    };
    screen(&mut app, 110, 10);
    app.sort_column("util");
    let before = screen(&mut app, 110, 10);
    let selected = app.selected.clone();
    let mut next = mixed();
    for d in &mut next.servers[1].devices {
        d.utilization_percent = Some(90);
    }
    app.update(next, std::time::Instant::now());
    let after = screen(&mut app, 110, 10);
    assert_eq!(
        after.lines().position(|l| l.contains('▶')),
        before.lines().position(|l| l.contains('▶')),
        "{after}"
    );
    assert_eq!(app.selected, selected);
}

#[test]
fn all_visible_alert_requires_explicit_scope_and_shows_trigger_evidence() {
    let mut app = App { status: Some(mixed()), alerts: vec![serde_json::from_value(json!({
        "id":"a1","targets":"all_visible","condition":"any_free",
        "triggered":{"alias":"train","at":"2026-12-20T12:34:56Z","devices":[{"vendor":"nvidia","id":"7"}]}
    })).unwrap()], ..Default::default() };
    screen(&mut app, 100, 24);
    app.press(KeyCode::Char(':'));
    for c in "add alert".chars() {
        app.press(KeyCode::Char(c));
    }
    let frame = screen(&mut app, 100, 24);
    assert!(
        frame.contains("fleetop alert add train") && frame.contains("All visible hosts"),
        "{frame}"
    );
    app.press(KeyCode::Down);
    app.press(KeyCode::Enter);
    app.press(KeyCode::Enter);
    let frame = screen(&mut app, 100, 24);
    assert!(
        frame.contains("All visible hosts") && !frame.contains("alert add train"),
        "{frame}"
    );
    app.press(KeyCode::Esc);
    app.press(KeyCode::Char(':'));
    for c in "remove alert".chars() {
        app.press(KeyCode::Char(c));
    }
    let frame = screen(&mut app, 100, 24);
    assert!(
        frame.contains("12:34:56") && frame.contains("NVIDIA 7"),
        "{frame}"
    );
}

#[test]
fn palette_keeps_active_scope_in_rule_and_statistics_commands() {
    let mut app = App {
        status: Some(mixed()),
        ..Default::default()
    };
    app.filters
        .edit(View::Status, "--group Lab --mine")
        .unwrap();
    screen(&mut app, 100, 24);
    for (name, expected) in [
        (
            "ignore rules",
            "fleetop ps --group Lab --mine --ignored --tui",
        ),
        (
            "statistics",
            "fleetop status --group Lab --mine --by-user --by-group --tui",
        ),
    ] {
        app.press(KeyCode::Char(':'));
        for c in name.chars() {
            app.press(KeyCode::Char(c));
        }
        let frame = screen(&mut app, 100, 24);
        assert!(frame.contains(expected), "{frame}");
        app.press(KeyCode::Esc);
    }
}

#[test]
fn truncated_command_can_be_read_to_the_end_without_editing() {
    let mut app = App {
        view: View::Free,
        status: Some(mixed()),
        ..Default::default()
    };
    app.filters
        .edit(
            View::Free,
            "--group LongResearchGroup --model H100 --min-count 42",
        )
        .unwrap();
    let frame = screen(&mut app, 28, 7);
    assert!(frame.contains("? More"), "{frame}");
    app.press(KeyCode::Char('?'));
    for _ in 0..10 {
        app.press(KeyCode::Down);
    }
    let frame = screen(&mut app, 28, 7);
    assert!(frame.contains("42 --tui"), "{frame}");
}
