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
fn resource_and_layout_switch_independently_on_the_selected_server() {
    let mut app = App {
        status: Some(mixed()),
        ..Default::default()
    };
    screen(&mut app, 80, 24);
    app.press(KeyCode::Down);
    app.press(KeyCode::Char('r'));
    let cards = screen(&mut app, 80, 24);
    assert!(
        cards.contains("CPU CARDS") && cards.contains("▶eval") && cards.contains("r GPU/CPU"),
        "{cards}"
    );
    app.press(KeyCode::Tab);
    let overview = screen(&mut app, 80, 24);
    assert!(
        overview.contains("CPU OVERVIEW") && overview.contains("▶eval"),
        "{overview}"
    );
    app.press(KeyCode::Char('r'));
    let gpu = screen(&mut app, 80, 24);
    assert!(gpu.contains("○ Free") && gpu.contains("▶eval"), "{gpu}");
}

#[test]
fn manual_scroll_keeps_the_visible_server_when_resource_changes() {
    let mut app = App {
        status: Some(cpu_status()),
        ..Default::default()
    };
    app.filters.edit(View::Status, "--mine").unwrap();
    screen(&mut app, 40, 12);
    app.press(KeyCode::PageDown);
    screen(&mut app, 40, 12);
    app.press(KeyCode::PageDown);
    let scrolled = screen(&mut app, 40, 12);
    assert!(scrolled.contains("eval"), "{scrolled}");
    app.press(KeyCode::Char('r'));
    app.receive_list(cpu_status(), false);
    let switched = screen(&mut app, 40, 12);
    assert!(
        switched.contains("eval") && !switched.contains("▶train"),
        "{switched}"
    );
}

#[test]
fn cpu_status_suspends_device_filters_and_restores_them_on_return() {
    let mut app = App {
        status: Some(cpu_status()),
        ..Default::default()
    };
    app.org.create_group("Lab").unwrap();
    app.filters
        .edit(View::Status, "--mine --vendor nvidia --group Lab")
        .unwrap();
    app.press(KeyCode::Char('r'));
    let query = app.subscription().options;
    assert!(!query.filter.mine && query.filter.vendor.is_none());
    app.receive_list(cpu_status(), false);
    let view = screen(&mut app, 100, 24);
    assert!(
        view.contains("--group Lab") && !view.contains("--mine") && view.contains("1.0/4 cores"),
        "{view}"
    );
    app.press(KeyCode::Char('f'));
    let panel = screen(&mut app, 100, 24);
    assert!(
        panel.contains("--search") && !panel.contains("--mine") && !panel.contains("--vendor"),
        "{panel}"
    );
    for c in " --search train".chars() {
        app.press(KeyCode::Char(c));
    }
    app.press(KeyCode::Enter);
    assert_eq!(
        app.subscription().options.cpu_search.as_deref(),
        Some("train")
    );
    app.receive_list(cpu_status(), false);
    app.press(KeyCode::Char('g'));
    let menu = screen(&mut app, 100, 24);
    assert!(
        menu.contains("fleetop status --search train --tui"),
        "{menu}"
    );
    app.press(KeyCode::Esc);
    for c in ":statistics".chars() {
        app.press(KeyCode::Char(c));
    }
    let stats = screen(&mut app, 100, 24);
    assert!(
        stats.contains("fleetop status --group Lab --search train --by-user --by-group --tui"),
        "{stats}"
    );
    app.press(KeyCode::Esc);
    app.press(KeyCode::Char('g'));
    app.press(KeyCode::Enter);
    assert!(app.subscription().options.scope.groups.is_empty());
    app.press(KeyCode::Char('r'));
    let restored = app.subscription().options.filter;
    assert!(restored.mine);
    assert_eq!(restored.vendor, Some(Vendor::Nvidia));
}

#[test]
fn paused_resource_switch_takes_only_the_first_matching_list() {
    let mut app = App::default();
    app.filters.edit(View::Status, "--mine").unwrap();
    let train = || {
        let mut status = cpu_status();
        status.servers.truncate(1);
        status
    };
    app.receive_list(train(), false);
    app.press(KeyCode::Char('p'));
    app.press(KeyCode::Char('r'));
    assert!(!app.subscription().options.filter.mine);
    assert!(!screen(&mut app, 120, 32).contains("train"));
    app.receive_list(cpu_status(), false);
    app.receive_list(train(), false);
    let cpu = screen(&mut app, 120, 32);
    assert!(
        cpu.contains("PAUSED") && cpu.contains("eval") && !cpu.contains("--mine"),
        "{cpu}"
    );

    app.press(KeyCode::Char('r'));
    app.receive_list(train(), false);
    let gpu = screen(&mut app, 120, 32);
    assert!(gpu.contains("--mine") && !gpu.contains("eval"), "{gpu}");
}

#[test]
fn paused_monitoring_change_takes_the_first_replacement_then_holds() {
    let mut app = App::default();
    app.change(View::Devices);
    app.receive_list(mixed(), false);
    app.press(KeyCode::Char('p'));

    let train = || {
        let mut status = single_mode("cpu_only");
        status.servers.truncate(1);
        status
    };
    assert!(app.receive_list(train(), false));
    assert_eq!(app.view, View::Status);
    assert!(app.subscription().options.cpu);
    assert!(app.receive_list(single_mode("cpu_only"), false));
    assert!(!app.receive_list(train(), false));
    let frame = screen(&mut app, 120, 32);
    assert!(
        frame.contains("PAUSED") && frame.contains("eval"),
        "{frame}"
    );
}

#[test]
fn only_status_and_inspect_subscribe_to_cpu_readings() {
    let mut app = App::default();
    assert!(app.subscription().options.cpu);
    for view in [View::Devices, View::Free, View::Ps] {
        app.change(view);
        assert!(!app.subscription().options.cpu);
        assert!(app.detail_subscription("train").options.cpu);
    }
}

fn cpu_status() -> Status {
    let mut data = serde_json::to_value(mixed()).unwrap();
    let server = &mut data["servers"][0];
    server["cpu_percent"] = json!(25);
    server["memory"] = json!({"used_mib":2048,"total_mib":8192});
    server["cpu"] = json!({
        "model":"EPYC", "cores":4, "used_cores":1.0,
        "logical":[{"id":0,"percent":0},{"id":1,"percent":null},{"id":2,"percent":100},{"id":3,"percent":0}],
        "trend":[0,null,100], "top":[["ana",0.8],["lee",0.2]]
    });
    serde_json::from_value(data).unwrap()
}

fn single_mode(mode: &str) -> Status {
    let mut data = json!(cpu_status());
    data["monitoring"] = json!(mode);
    data["inspection"] = json!({"load":1.5,"uptime_seconds":42,"logged_in":["lee"],
        "history":{"cpu_percent":[],"devices":[]}});
    data["servers"][0]["jobs"] = json!([{"pid":73,"program":"fit","cpu_percent":63,"devices":[]}]);
    serde_json::from_value(data).unwrap()
}

#[test]
fn live_monitoring_changes_force_available_views_and_hide_shortcuts() {
    let mut app = App::default();
    app.receive_list(single_mode("gpu_only"), false);
    app.press(KeyCode::Char('r'));
    let gpu = screen(&mut app, 120, 24);
    assert!(
        gpu.contains("RAM") && gpu.contains("H100") && !gpu.contains("CPU"),
        "{gpu}"
    );
    app.press(KeyCode::Char('4'));
    app.receive_list(single_mode("cpu_only"), false);
    app.press(KeyCode::Char('r'));
    app.press(KeyCode::Char('5'));
    let cpu = screen(&mut app, 120, 24);
    assert!(cpu.contains("CPU CARDS") && cpu.contains("RAM"), "{cpu}");
    for text in ["GPU", "H100", "Devices", "Free", "PS", " free"] {
        assert!(!cpu.contains(text), "{cpu}");
    }
    app.receive_list(cpu_status(), false);
    assert!(screen(&mut app, 120, 24).contains("r GPU/CPU"));
}

#[test]
fn gpu_only_keeps_job_details_without_cpu_columns_history_or_sort() {
    let mut app = App::default();
    app.change(View::Ps);
    app.filters.edit(View::Ps, "--sort cpu").unwrap();
    app.receive_list(single_mode("gpu_only"), false);
    let jobs = screen(&mut app, 120, 24);
    assert!(
        jobs.contains("fit") && !jobs.to_lowercase().contains("cpu") && !jobs.contains("63%"),
        "{jobs}"
    );
    assert!(app.edited_filters("--sort cpu").is_err());
    app.press(KeyCode::Enter);
    app.detail = Some(single_mode("gpu_only"));
    let detail = screen(&mut app, 120, 100);
    for field in ["RAM", "Uptime", "Logged in", "PID 73", "Memory"] {
        assert!(detail.contains(field), "{detail}");
    }
    for field in ["CPU", "Load", "cores", "63%"] {
        assert!(!detail.contains(field), "{detail}");
    }
}

#[test]
fn monitoring_change_keeps_unrelated_edits_but_closes_disabled_actions() {
    let mut app = App::default();
    app.receive_list(mixed(), false);
    screen(&mut app, 100, 24);
    for c in ":edit note".chars() {
        app.press(KeyCode::Char(c));
    }
    app.press(KeyCode::Enter);
    for c in "keep me".chars() {
        app.press(KeyCode::Char(c));
    }
    app.receive_list(single_mode("gpu_only"), false);
    assert!(screen(&mut app, 100, 24).contains("keep me"));
    app.press(KeyCode::Esc);
    for c in ":add alert".chars() {
        app.press(KeyCode::Char(c));
    }
    app.press(KeyCode::Enter);
    app.receive_list(single_mode("cpu_only"), false);
    assert!(app.panel.is_none());
}

#[test]
fn filter_draft_survives_switch_to_cpu_only_without_device_hints() {
    let mut app = App::default();
    app.receive_list(mixed(), false);
    for c in "f--group Lab".chars() {
        app.press(KeyCode::Char(c));
    }
    app.receive_list(single_mode("cpu_only"), false);
    let frame = screen(&mut app, 100, 24);
    assert!(
        frame.contains("--group Lab") && frame.contains("--pinned"),
        "{frame}"
    );
    assert!(
        !frame.contains("--vendor") && !frame.contains("--mine"),
        "{frame}"
    );
}

#[test]
fn cpu_only_palette_and_statistics_keep_groups_without_device_actions() {
    let mut app = App::default();
    app.receive_list(single_mode("cpu_only"), false);
    screen(&mut app, 100, 24);
    for query in [
        "add alert",
        "ignore rules",
        "fleetop ps",
        "fleetop free",
        "fleetop devices",
        "--by-user",
    ] {
        app.press(KeyCode::Char(':'));
        for c in query.chars() {
            app.press(KeyCode::Char(c));
        }
        let frame = screen(&mut app, 90, 21);
        assert!(!frame.contains('▶'), "{frame}");
        app.press(KeyCode::Esc);
    }
    app.press(KeyCode::Char('t'));
    let stats = screen(&mut app, 100, 24);
    assert!(
        stats.contains("Groups") && !stats.contains("Users") && !stats.contains("free"),
        "{stats}"
    );
}

#[test]
fn cpu_cards_show_logical_heat_usage_and_top_logins_even_without_color() {
    let mut app = App {
        status: Some(cpu_status()),
        mono: true,
        ..Default::default()
    };
    app.press(KeyCode::Char('r'));
    let cards = screen(&mut app, 80, 24);
    for text in [
        "EPYC",
        "CPU 25%",
        "1.0/4 cores",
        "░·█░",
        "▁·█",
        "RAM 2/8G",
        "ana 0.8",
        "You (lee) 0.2",
        "8×H100",
    ] {
        assert!(cards.contains(text), "{text} missing: {cards}");
    }
    app.press(KeyCode::Char(']'));
    assert!(screen(&mut app, 80, 24).contains("CPU 1 · —"));
    app.press(KeyCode::Tab);
    let overview = screen(&mut app, 80, 24);
    assert!(
        overview.contains("░·█░") && overview.contains("RAM 2/8G") && !overview.contains("H100"),
        "{overview}"
    );
}

#[test]
fn inspect_switches_in_place_to_flat_cpu_processes_and_back() {
    let mut detail = cpu_status();
    detail.inspection = Some(serde_json::from_value(json!({"load":1.75})).unwrap());
    detail.servers[0].cpu.as_mut().unwrap().processes = Some(
        serde_json::from_value(json!([
            {"pid":84,"user":"ana","program":"compile","percent":125.5},
            {"pid":31,"user":"lee","program":"index","percent":null}
        ]))
        .unwrap(),
    );
    let mut app = App {
        status: Some(mixed()),
        detail: Some(detail),
        ..Default::default()
    };
    screen(&mut app, 120, 24);
    app.press(KeyCode::Enter);
    app.press(KeyCode::Char('r'));
    let frame = screen(&mut app, 120, 24);
    for text in [
        "Inspect · train",
        "eval",
        "CPU 2: 100%",
        "Load 1.75",
        "▁·█",
        "RAM",
        "125.5%",
        "compile",
        "index",
    ] {
        assert!(frame.contains(text), "{text} missing: {frame}");
    }
    assert!(frame.find("compile") < frame.find("index") && !frame.contains("DEVICES"));
    app.press(KeyCode::Char('r'));
    assert!(screen(&mut app, 120, 24).contains("DEVICES"));
}

#[test]
fn switching_resource_in_inspect_keeps_the_original_card_visible_on_return() {
    let mut app = App {
        status: Some(cpu_status()),
        ..Default::default()
    };
    app.filters.edit(View::Status, "--mine").unwrap();
    screen(&mut app, 80, 12);
    app.press(KeyCode::Down);
    screen(&mut app, 80, 12);
    app.press(KeyCode::Enter);
    app.press(KeyCode::Char('r'));
    app.receive_list(cpu_status(), false);
    screen(&mut app, 80, 12);
    app.press(KeyCode::Up);
    let inspect = screen(&mut app, 80, 12);
    assert!(inspect.contains("Inspect · train"), "{inspect}");
    app.press(KeyCode::Esc);
    let frame = screen(&mut app, 80, 12);
    assert!(frame.contains("▶eval"), "{frame}");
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
    app.receive_list(mixed(), false);
    screen(&mut app, 125, 30);
    app.receive_list(mixed(), false);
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
    app.show_list(next, now);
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
    app.receive_list(next, false);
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
