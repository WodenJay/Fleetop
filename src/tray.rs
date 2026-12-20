use gpui_kit::{AsyncApp, Entity, QuitMode};
use std::time::Instant;
use tray_icon::{
    MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem},
};

use crate::{app::Fleetop, peek};

pub enum Command {
    Show,
    Peek(peek::Event),
    Exit,
}

// Keep the view (including its polling tasks) alive independently of the native
// window. GPUI's application hide is a no-op on Windows and Linux.
pub async fn run(
    view: Entity<Fleetop>,
    relaunches: Option<std::net::TcpListener>,
    cx: &mut AsyncApp,
) -> anyhow::Result<()> {
    let image = image::load_from_memory(include_bytes!("../docs/assets/icon.png"))?.into_rgba8();
    let (width, height) = image.dimensions();
    let menu = Menu::new();
    menu.append(&MenuItem::new("Exit", true, None))?;
    let _tray = TrayIconBuilder::new()
        .with_icon(tray_icon::Icon::from_rgba(image.into_raw(), width, height)?)
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip("Fleetop")
        .build()?;
    let (send, events) = async_channel::unbounded();
    if let Some(listener) = relaunches {
        let show = send.clone();
        std::thread::spawn(move || {
            for _ in listener.incoming() {
                if show.try_send(Command::Show).is_err() {
                    break;
                }
            }
        });
    }
    let shortcut = send.clone();
    global_hotkey::GlobalHotKeyEvent::set_event_handler(Some(
        move |event: global_hotkey::GlobalHotKeyEvent| {
            let now = Instant::now();
            let event = match event.state {
                global_hotkey::HotKeyState::Pressed => peek::Event::Press(now),
                global_hotkey::HotKeyState::Released => peek::Event::Release(now),
            };
            let _ = shortcut.try_send(Command::Peek(event));
        },
    ));
    // Register only now: an event before the handler is set would disable it for good.
    cx.update(|cx| view.update(cx, |app, _| app.sync_hotkey()));
    peek::start(&view, send.clone(), cx);
    let show = send.clone();
    TrayIconEvent::set_event_handler(Some(move |event| {
        if matches!(
            event,
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
        ) {
            let _ = show.try_send(Command::Show);
        }
    }));
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |_| {
        let _ = send.try_send(Command::Exit);
    })));
    cx.update(|cx| cx.set_quit_mode(QuitMode::Explicit));
    while let Ok(command) = events.recv().await {
        match command {
            Command::Exit => {
                cx.update(|cx| cx.quit());
                break;
            }
            Command::Show => {
                peek::dismiss(&view, cx).await;
                show_main(&view, cx).await;
            }
            Command::Peek(event) => {
                let (active, peeks) = cx.update(|cx| {
                    let app = view.read(cx);
                    (app.hotkey.active(), app.peeks())
                });
                match event {
                    // Queued before recording or switching to Quit released the shortcut.
                    peek::Event::Press(_) if !active => {}
                    peek::Event::Press(_) if !peeks => toggle(&view, cx).await,
                    event => peek::handle(event, &view, cx).await,
                }
            }
        }
    }
    Ok(())
}

async fn toggle(view: &Entity<Fleetop>, cx: &mut AsyncApp) {
    let window = cx.update(|cx| {
        cx.activate(true);
        view.read(cx).window
    });
    // Showing also restores a minimized window, which is never the active one.
    let active = window.update(cx, |_, window, _| window.is_window_active());
    if active.is_ok_and(|active| active) {
        let _ = window.update(cx, |_, window, cx| {
            view.update(cx, |app, cx| app.closing(window, cx));
            window.remove_window();
        });
    } else {
        show_main(view, cx).await;
    }
}

/// Brings the main window to the front, and opens it again if it is gone.
pub async fn show_main(view: &Entity<Fleetop>, cx: &mut AsyncApp) {
    let window = cx.update(|cx| {
        cx.activate(true);
        view.read(cx).window
    });
    if window
        .update(cx, |_, window, _| {
            // The UI harness reuses the open window without taking the foreground.
            if crate::UI_SMOKE.get().is_none() {
                window.activate_window();
            }
        })
        .is_ok()
    {
        return;
    }
    let view = view.clone();
    let opening = cx.update(|cx| {
        let app = view.read(cx);
        let options = crate::window_options(&app.layout, app.last_bounds, cx);
        gpui_kit::open_window(options, cx, move |window, cx| {
            window.set_window_title("Fleetop");
            crate::park(window);
            view.update(cx, |app, cx| app.reattach(window, cx));
            view
        })
    });
    if let Err(error) = opening.await {
        eprintln!("Cannot restore Fleetop: {error:#}");
    }
}
