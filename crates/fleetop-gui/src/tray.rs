use gpui_kit::{AsyncApp, Entity, QuitMode};
use tray_icon::{
    MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem},
};

use crate::{
    Startup,
    app::{Fleetop, window},
    peek,
};

pub enum Command {
    Show,
    Peek(peek::Event),
    Exit,
}

#[derive(Debug, PartialEq, Eq)]
enum WithoutTray {
    KeepWindow,
    Listen,
    ShowWindow,
    Quit,
}

fn without_tray(startup: Startup, can_relaunch: bool) -> WithoutTray {
    match startup {
        Startup::Foreground => WithoutTray::KeepWindow,
        // At login the desktop may not have a tray yet. Never show a window unasked.
        Startup::Login if can_relaunch => WithoutTray::Listen,
        Startup::Login => WithoutTray::Quit,
        Startup::ResumeBackground => WithoutTray::ShowWindow,
    }
}

fn create() -> anyhow::Result<tray_icon::TrayIcon> {
    let image = image::load_from_memory(include_bytes!("../assets/icon.png"))?.into_rgba8();
    let (width, height) = image.dimensions();
    let menu = Menu::new();
    menu.append(&MenuItem::new("Exit", true, None))?;
    Ok(TrayIconBuilder::new()
        .with_icon(tray_icon::Icon::from_rgba(image.into_raw(), width, height)?)
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip("Fleetop")
        .build()?)
}

// Keep the view (including its polling tasks) alive independently of the native
// window. GPUI's application hide is a no-op on Windows and Linux.
pub async fn run(
    view: Entity<Fleetop>,
    relaunches: Option<std::net::TcpListener>,
    startup: Startup,
    cx: &mut AsyncApp,
) -> anyhow::Result<()> {
    let _tray = match create() {
        Ok(icon) => Some(icon),
        Err(err) => match without_tray(startup, relaunches.is_some()) {
            WithoutTray::Listen => {
                eprintln!("Tray unavailable: {err}");
                None
            }
            WithoutTray::KeepWindow => return Err(err),
            WithoutTray::Quit => {
                cx.update(|cx| cx.quit());
                return Err(err);
            }
            WithoutTray::ShowWindow => {
                window::show(&view, cx).await;
                cx.update(|cx| {
                    cx.set_quit_mode(QuitMode::LastWindowClosed);
                    if !view.read(cx).main.open(cx) {
                        cx.quit();
                    }
                });
                return Err(err);
            }
        },
    };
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
            let event = match event.state {
                global_hotkey::HotKeyState::Pressed => peek::Event::Press,
                global_hotkey::HotKeyState::Released => {
                    peek::Event::Release(peek::Release::MainKey)
                }
            };
            let _ = shortcut.try_send(Command::Peek(event));
        },
    ));
    // Register only now: an event before the handler is set would disable it for good.
    cx.update(|cx| view.update(cx, |app, _| app.sync_hotkey()));
    let peeking = send.clone();
    let send_peek = move |event| {
        let _ = peeking.try_send(Command::Peek(event));
    };
    peek::start(&view, send_peek, cx);
    let tray_commands = send.clone();
    let on_tray_event = move |event| {
        let TrayIconEvent::Click {
            button,
            button_state,
            ..
        } = event
        else {
            return;
        };
        let command = match (button, button_state) {
            (MouseButton::Left, MouseButtonState::Up) => Command::Show,
            // The offscreen harness must not register a real shortcut.
            (MouseButton::Middle, state) if crate::UI_SMOKE.get().is_some() => {
                Command::Peek(match state {
                    MouseButtonState::Down => peek::Event::Press,
                    MouseButtonState::Up => peek::Event::Release(peek::Release::MainKey),
                })
            }
            _ => return,
        };
        let _ = tray_commands.try_send(command);
    };
    #[cfg(debug_assertions)]
    if crate::UI_SMOKE.get().is_some()
        && let Some(icon) = &_tray
    {
        smoke_clicks(icon.id().clone(), on_tray_event.clone());
    }
    TrayIconEvent::set_event_handler(Some(on_tray_event));
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |_| {
        let _ = send.try_send(Command::Exit);
    })));
    cx.update(|cx| cx.set_quit_mode(QuitMode::Explicit));
    while let Ok(command) = events.recv().await {
        match command {
            Command::Exit => {
                if view.update(cx, |app, cx| app.finish_note(cx)) {
                    cx.update(|cx| cx.quit());
                    break;
                }
                window::show(&view, cx).await;
            }
            Command::Show => {
                peek::dismiss(&view, cx).await;
                window::show(&view, cx).await;
            }
            Command::Peek(event) if crate::UI_SMOKE.get().is_some() => {
                peek::handle(event, &view, cx).await;
            }
            Command::Peek(event) => {
                let (active, peeks) = cx.update(|cx| {
                    let app = view.read(cx);
                    (app.hotkey.active(), app.peeks())
                });
                match event {
                    // Queued before recording or switching to Quit released the shortcut.
                    peek::Event::Press if !active => {}
                    peek::Event::Press if !peeks => toggle(&view, cx).await,
                    event => peek::handle(event, &view, cx).await,
                }
            }
        }
    }
    Ok(())
}

// Explorer may not expose a tray rectangle, so tray-icon can discard synthetic
// window messages before they reach Fleetop. Feed the same callback directly.
#[cfg(debug_assertions)]
fn smoke_clicks(id: tray_icon::TrayIconId, handler: impl Fn(TrayIconEvent) + Send + 'static) {
    std::thread::spawn(move || {
        for line in std::io::stdin().lines().map_while(Result::ok) {
            let (button, button_state) = match line.as_str() {
                "left-up" => (MouseButton::Left, MouseButtonState::Up),
                "middle-down" => (MouseButton::Middle, MouseButtonState::Down),
                "middle-up" => (MouseButton::Middle, MouseButtonState::Up),
                _ => continue,
            };
            handler(TrayIconEvent::Click {
                id: id.clone(),
                position: Default::default(),
                rect: Default::default(),
                button,
                button_state,
            });
        }
    });
}

async fn toggle(view: &Entity<Fleetop>, cx: &mut AsyncApp) {
    let main = cx.update(|cx| view.read(cx).main.handle());
    // Showing also restores a minimized window, which is never the active one.
    let active = main.update(cx, |_, window, _| window.is_window_active());
    if active.is_ok_and(|active| active) {
        let _ = main.update(cx, |_, window, cx| {
            view.update(cx, |app, cx| app.hide(window, cx))
        });
    } else {
        window::show(view, cx).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_without_a_tray_stays_hidden_only_if_reachable() {
        assert_eq!(without_tray(Startup::Login, true), WithoutTray::Listen);
        assert_eq!(without_tray(Startup::Login, false), WithoutTray::Quit);
    }

    #[test]
    fn without_a_tray_only_a_background_update_needs_a_new_window() {
        for listener in [false, true] {
            assert_eq!(
                without_tray(Startup::Foreground, listener),
                WithoutTray::KeepWindow
            );
            assert_eq!(
                without_tray(Startup::ResumeBackground, listener),
                WithoutTray::ShowWindow
            );
        }
    }
}
