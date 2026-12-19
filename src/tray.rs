use gpui_kit::{AsyncApp, Entity, QuitMode, WindowBounds};
use tray_icon::{
    MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem},
};

use crate::app::Fleetop;

enum Command {
    Show,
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
        if matches!(command, Command::Exit) {
            cx.update(|cx| cx.quit());
            break;
        }
        let handle = cx.update(|cx| {
            cx.activate(true);
            view.read(cx).window
        });
        if handle
            .update(cx, |_, window, _| {
                // The UI harness reuses the open window without taking the foreground.
                if crate::UI_SMOKE.get().is_none() {
                    window.activate_window();
                }
            })
            .is_err()
        {
            let view = view.clone();
            let opening = cx.update(|cx| {
                let app = view.read(cx);
                let mut options = crate::window_options(&app.layout, cx);
                options.window_bounds = app.last_bounds.or(options.window_bounds);
                // GPUI drops the size of off-display bounds; `park` moves the window again.
                if crate::UI_SMOKE.get().is_some()
                    && let Some(WindowBounds::Windowed(bounds)) = &mut options.window_bounds
                {
                    bounds.origin = Default::default();
                }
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
    }
    Ok(())
}
