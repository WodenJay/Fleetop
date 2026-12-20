#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod app;
mod hotkey;
mod instance;
mod model;
mod monitor;
mod peek;
#[cfg(windows)]
mod process;
mod settings;
mod sound;
mod ssh;
#[cfg(test)]
mod test_support;
mod tray;
mod ui;
mod update;

use gpui_kit::{AppContext, TaskExt};

// Set only by the debug UI harness, before any background work starts.
static UI_SMOKE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

fn main() {
    match std::env::args_os()
        .nth(1)
        .as_deref()
        .and_then(|arg| arg.to_str())
    {
        Some("--ui-smoke") => {
            #[cfg(not(debug_assertions))]
            std::process::exit(2);
            #[cfg(debug_assertions)]
            UI_SMOKE.set(std::env::current_dir().unwrap()).unwrap();
        }
        Some("--version") => {
            println!("fleetop {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        #[cfg(unix)]
        Some("--install-update") => {
            if let Err(err) = update::run_helper() {
                eprintln!("Update failed: {err:#}");
                std::process::exit(1);
            }
            return;
        }
        _ => {}
    }
    let handoff = update::restart_dir();
    let dir = UI_SMOKE.get().cloned().unwrap_or_else(instance::directory);
    let Some(_instance) =
        instance::acquire(&dir, handoff.is_some()).expect("lock Fleetop instance")
    else {
        // A relaunch, e.g. double-clicking the app while it sits in the tray.
        #[cfg(windows)]
        // SAFETY: plain Win32 call; lets the running instance take the foreground.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(
                windows_sys::Win32::UI::WindowsAndMessaging::ASFW_ANY,
            );
        }
        let _ = instance::show(&dir);
        return;
    };
    let relaunches = instance::listen(&dir)
        .inspect_err(|err| eprintln!("Cannot listen for relaunches: {err}"))
        .ok();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            cx.set_quit_mode(gpui_kit::QuitMode::LastWindowClosed);
            let path = UI_SMOKE
                .get()
                .cloned()
                .or_else(dirs::config_dir)
                .map(|dir| dir.join("Fleetop/layout.json"));
            let layout = settings::Layout::open(path);
            let options = app::window::options(&layout, None, cx);
            let opening = app::window::open(options, cx, move |window, cx| {
                cx.new(|cx| app::Fleetop::new(layout, window, cx))
            });
            cx.spawn(async move |cx| {
                let (_, view) = opening.await?;
                if let Some(work) = handoff {
                    update::window_opened(work);
                }
                if UI_SMOKE.get().is_none()
                    || std::env::args_os()
                        .nth(2)
                        .is_some_and(|arg| arg == "--tray")
                {
                    tray::run(view, relaunches, cx).await?;
                }
                anyhow::Ok(())
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
