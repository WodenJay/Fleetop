use crate::{
    app::{Fleetop, window},
    peek,
};
use gpui_kit::{AsyncApp, Entity, QuitMode};

enum Command {
    Show,
    Peek(peek::Event),
}

pub async fn run(
    view: Entity<Fleetop>,
    relaunches: Option<std::net::TcpListener>,
    cx: &mut AsyncApp,
) {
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
    peek::start(
        &view,
        move |event| {
            let _ = peeking.try_send(Command::Peek(event));
        },
        cx,
    );
    #[cfg(debug_assertions)]
    if crate::UI_SMOKE.get().is_some() {
        std::thread::spawn(move || {
            for line in std::io::stdin().lines().map_while(Result::ok) {
                let command = match line.as_str() {
                    "left-up" => Command::Show,
                    "middle-down" => Command::Peek(peek::Event::Press),
                    "middle-up" => Command::Peek(peek::Event::Release(peek::Release::MainKey)),
                    _ => continue,
                };
                let _ = send.try_send(command);
            }
        });
    }
    cx.update(|cx| cx.set_quit_mode(QuitMode::Explicit));
    while let Ok(command) = events.recv().await {
        match command {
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
                    peek::Event::Press if !active => {}
                    peek::Event::Press if !peeks => toggle(&view, cx).await,
                    event => peek::handle(event, &view, cx).await,
                }
            }
        }
    }
}

async fn toggle(view: &Entity<Fleetop>, cx: &mut AsyncApp) {
    let main = cx.update(|cx| view.read(cx).main.handle());
    let active = main.update(cx, |_, window, _| window.is_window_active());
    if active.is_ok_and(|active| active) {
        let _ = main.update(cx, |_, window, cx| {
            view.update(cx, |app, cx| app.hide(window, cx))
        });
    } else {
        window::show(view, cx).await;
    }
}
