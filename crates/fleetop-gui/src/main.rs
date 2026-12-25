#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod app;
mod hotkey;
mod instance;
use fleetop_core::model;
#[cfg(test)]
mod monitor;
mod peek;
#[cfg(windows)]
use fleetop_core::process;
mod activation;
mod settings;
mod ssh;
#[cfg(test)]
mod test_support;
#[cfg(test)]
#[allow(
    dead_code,
    reason = "GUI tests use only part of the shared core fixture"
)]
mod support {
    use fleetop_core::daemon::Client;
    include!("../../fleetop-core/tests/support/mod.rs");
}
mod ui;
mod update;

use gpui_kit::{AppContext, TaskExt};

// Set only after the UI harness's working directory matches its isolated home.
static UI_SMOKE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

#[cfg(target_os = "linux")]
use fleetop_core::daemon::appimage;

fn ci_smoke() -> bool {
    cfg!(unix) && std::env::args_os().nth(2).is_some_and(|arg| arg == "--ci")
}

// Never acquire the instance lock, activate another window or attach to settings.
fn check_startup() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(|cx| {
            gpui_kit::init(cx);
            cx.set_quit_mode(gpui_kit::QuitMode::Explicit);
            let opening = app::window::open_background(cx, |window, cx| {
                cx.new(|cx| {
                    app::Fleetop::new(
                        Default::default(),
                        Default::default(),
                        Default::default(),
                        window,
                        cx,
                    )
                })
            });
            cx.spawn(async move |cx| {
                match opening.await {
                    Ok(_) => println!("fleetop-gui {} ready", fleetop_core::VERSION),
                    Err(error) => eprintln!("Desktop startup failed: {error:#}"),
                }
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
}

fn main() {
    fleetop_core::daemon::entry(fleetop_core::daemon::Component::Gui);
    match std::env::args_os()
        .nth(1)
        .as_deref()
        .and_then(|arg| arg.to_str())
    {
        Some("--ui-smoke") => {
            let root = std::env::current_dir().unwrap();
            if std::env::var_os("FLEETOP_HOME").and_then(|path| std::fs::canonicalize(path).ok())
                != Some(root.canonicalize().unwrap())
            {
                std::process::exit(2);
            }
            // Exercise the packaged desktop's first subscription without a display.
            if std::env::args_os()
                .nth(2)
                .is_some_and(|arg| arg == "--package")
            {
                let (_, handoff) = update::Resume::take();
                fleetop_core::daemon::Client::start()
                    .unwrap()
                    .dashboard()
                    .next_frame()
                    .unwrap();
                std::fs::write(root.join("desktop.ready"), b"").unwrap();
                if let Some(handoff) = handoff {
                    futures_lite::future::block_on(
                        handoff.window_opened(&root.join("update-history"), || {}),
                    );
                }
                return;
            }
            #[cfg(not(debug_assertions))]
            if !ci_smoke() {
                std::process::exit(2);
            }
            #[cfg(debug_assertions)]
            {
                if std::env::args_os()
                    .nth(2)
                    .is_some_and(|arg| arg == "--stop")
                {
                    fleetop_core::daemon::Client::stop().unwrap();
                    return;
                }
                if std::env::args_os()
                    .nth(2)
                    .is_some_and(|arg| arg == "--show")
                {
                    fleetop_core::daemon::Client::connect_isolated(&root)
                        .unwrap()
                        .unwrap()
                        .show_gui()
                        .unwrap();
                    return;
                }
                if let Some(arg @ ("--press" | "--release" | "--tap")) =
                    std::env::args().nth(2).as_deref()
                {
                    let mut client = fleetop_core::daemon::Client::connect_isolated(&root)
                        .unwrap()
                        .unwrap();
                    client.simulate_shortcut(arg != "--release").unwrap();
                    if arg == "--tap" {
                        client.simulate_shortcut(false).unwrap();
                    }
                    return;
                }
            }
            UI_SMOKE.set(root).unwrap();
        }
        Some("--version") => {
            if std::env::args_os()
                .nth(2)
                .is_some_and(|arg| arg == "--check-startup")
            {
                check_startup();
            } else {
                println!("fleetop-gui {}", fleetop_core::VERSION);
            }
            return;
        }
        _ => {}
    }
    let shortcut = std::env::args_os().any(|arg| arg == "--shortcut");
    let (resume, handoff) = update::Resume::take();
    let dir = instance::directory();
    let Some(_instance) =
        instance::acquire(&dir, handoff.is_some()).expect("lock Fleetop instance")
    else {
        if shortcut {
            return;
        }
        // Only another desktop launch can own the GUI instance lock.
        #[cfg(windows)]
        if UI_SMOKE.get().is_none() {
            // SAFETY: ASFW_ANY is the Win32 sentinel for granting foreground access without a PID.
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(
                    windows_sys::Win32::UI::WindowsAndMessaging::ASFW_ANY,
                );
            }
        }
        let _ = instance::show(&dir);
        return;
    };
    #[cfg(debug_assertions)]
    if let Some(root) = UI_SMOKE.get() {
        std::fs::write(root.join("gui.pid"), std::process::id().to_string()).unwrap();
    }
    let relaunches = instance::listen(&dir)
        .inspect_err(|err| eprintln!("Cannot listen for relaunches: {err}"))
        .ok();
    let application = gpui_kit::application();
    #[cfg(windows)]
    if shortcut {
        // Match gpui-component's theme/mono_font.rs probe so DirectWrite's
        // missing-font lookup overlaps graphics startup instead of blocking init.
        let text = application.text_system();
        application
            .background_executor()
            .spawn(async move {
                text.prewarm_fonts(&[gpui_kit::font("gpui-kit-font-that-is-not-installed")]);
            })
            .detach();
    }
    #[cfg(target_os = "macos")]
    application.on_reopen(move |_| {
        // Finder and the Dock can reopen the app without starting a second process.
        let _ = instance::show(&dir);
    });
    application
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            let background = resume.background || shortcut;
            cx.set_quit_mode(if background {
                gpui_kit::QuitMode::Explicit
            } else {
                gpui_kit::QuitMode::LastWindowClosed
            });
            let path = UI_SMOKE
                .get()
                .map(|dir| dir.join("Fleetop/layout.json"))
                .or_else(fleetop_core::settings::path);
            let layout = settings::Layout::open(path);
            let session = if background || layout.error.is_some() {
                None
            } else {
                ui::session::Session::load(layout.pending_note.is_some())
            };
            let restoring = session.is_some();
            let options = app::window::options(&layout, session.as_ref().map(|s| s.placement), cx);
            let build = move |window: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
                cx.new(|cx| {
                    app::Fleetop::new(layout, resume, session.unwrap_or_default(), window, cx)
                })
            };
            let opening = if background {
                app::window::open_background(cx, build)
            } else {
                let opening = app::window::open(options, cx, build);
                cx.spawn(async move |_| Ok(opening.await?.1))
            };
            cx.spawn(async move |cx| {
                let view = match opening.await {
                    Ok(view) => view,
                    Err(err) => {
                        // No window will close to end the app. The helper then rolls back.
                        if background {
                            cx.update(|cx| cx.quit());
                        }
                        return Err(err);
                    }
                };
                let finish_restore = move || {
                    if restoring {
                        ui::session::Session::clear();
                    }
                };
                if let Some(root) = UI_SMOKE.get().filter(|_| ci_smoke()) {
                    std::fs::write(root.join("window.ready"), b"")?;
                }
                if let Some(handoff) = handoff {
                    cx.background_spawn(async move {
                        handoff
                            .window_opened(&update::history::path(), finish_restore)
                            .await;
                    })
                    .detach();
                } else {
                    finish_restore();
                }
                if UI_SMOKE.get().is_none()
                    || std::env::args_os()
                        .nth(2)
                        .is_some_and(|arg| arg == "--tray")
                {
                    activation::run(view, shortcut, relaunches, cx).await;
                }
                anyhow::Ok(())
            })
            .detach_and_log_err(cx);
        });
}
