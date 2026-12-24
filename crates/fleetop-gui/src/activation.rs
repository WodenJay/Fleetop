use crate::{
    app::{Fleetop, window},
    peek,
};
use fleetop_core::daemon::{Client, shortcut::Shortcut};
use gpui_kit::{AsyncApp, Entity, QuitMode, Task};
use std::time::Duration;

const RETENTION: Duration = Duration::from_secs(60);

fn expire_idle(view: Entity<Fleetop>, cx: &mut AsyncApp) -> Task<()> {
    cx.spawn(async move |cx| {
        let executor = cx.background_executor();
        if let Some(root) = crate::UI_SMOKE.get() {
            let clock = || {
                std::fs::read_to_string(root.join("clock"))
                    .ok()
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .unwrap_or_default()
            };
            let deadline = clock() + RETENTION.as_secs();
            std::fs::write(root.join("idle"), deadline.to_string()).unwrap();
            while clock() < deadline {
                executor.timer(Duration::from_millis(20)).await;
            }
        } else {
            executor.timer(RETENTION).await;
        }
        cx.update(|cx| {
            view.update(cx, |app, cx| {
                if !app.main.open(cx) && !app.peek.showing() && app.finish_note(cx) {
                    cx.quit();
                }
            });
        });
    })
}

enum Command {
    Show,
    Shortcut(Shortcut),
    Peek(peek::Event),
}

pub async fn run(
    view: Entity<Fleetop>,
    shortcut: bool,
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
        let send = send.clone();
        std::thread::spawn(move || {
            for line in std::io::stdin().lines().map_while(Result::ok) {
                let command = match line.as_str() {
                    "left-up" => Command::Show,
                    "middle-down" => Command::Shortcut(Shortcut::Peek),
                    "middle-up" => Command::Shortcut(Shortcut::Release),
                    _ => continue,
                };
                let _ = send.try_send(command);
            }
        });
    }
    cx.update(|cx| cx.set_quit_mode(QuitMode::Explicit));
    // A cold release can cancel the pending shortcut before we subscribe.
    let mut expiry = shortcut.then(|| expire_idle(view.clone(), cx));
    while let Ok(command) = events.recv().await {
        let event = match command {
            Command::Show => {
                expiry = None;
                peek::dismiss(&view, cx).await;
                window::show(&view, cx).await;
                continue;
            }
            Command::Shortcut(Shortcut::Toggle) => {
                expiry = None;
                toggle(&view, cx).await;
                continue;
            }
            Command::Shortcut(Shortcut::Peek) => {
                expiry = None;
                peek::Event::Press
            }
            Command::Shortcut(Shortcut::Release) => peek::Event::Release(peek::Release::MainKey),
            Command::Shortcut(Shortcut::Interrupt) => {
                peek::Event::Release(peek::Release::Interrupted)
            }
            Command::Peek(peek::Event::Connect) => {
                // Only claim a pending cold Peek after its hidden window is ready.
                peek::handle(peek::Event::Configure, &view, cx).await;
                let send = send.clone();
                std::thread::spawn(move || {
                    if let Ok(Some(client)) = Client::connect() {
                        let _ = client.shortcuts(|event| {
                            let _ = send.try_send(Command::Shortcut(event));
                        });
                    }
                    let _ = send.try_send(Command::Shortcut(Shortcut::Interrupt));
                });
                continue;
            }
            Command::Peek(event) => event,
        };
        peek::handle(event, &view, cx).await;
        if expiry.is_none()
            && cx.update(|cx| {
                let app = view.read(cx);
                !app.peek.showing() && !app.main.open(cx)
            })
        {
            expiry = Some(expire_idle(view.clone(), cx));
        }
    }
}

async fn toggle(view: &Entity<Fleetop>, cx: &mut AsyncApp) {
    let main = cx.update(|cx| view.read(cx).main.handle());
    let active = main.update(cx, |_, window, _| {
        #[cfg(windows)]
        {
            peek::native::Native::of(window).is_ok_and(|native| native.focused())
        }
        #[cfg(not(windows))]
        {
            window.is_window_active()
        }
    });
    if active.is_ok_and(|active| active) {
        let _ = main.update(cx, |_, window, cx| {
            view.update(cx, |app, cx| app.hide(window, cx))
        });
    } else {
        window::show(view, cx).await;
    }
}
