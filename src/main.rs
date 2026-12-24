#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod app;
mod autostart;
mod hotkey;
mod instance;
mod model;
mod monitor;
mod peek;
#[cfg(windows)]
mod process;
mod settings;
mod sounds;
mod ssh;
#[cfg(test)]
mod test_support;
mod tray;
mod ui;
mod update;

use gpui_kit::{AppContext, TaskExt};

// Set only by the debug UI harness, before any background work starts.
static UI_SMOKE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

// Both updates and automatic startup need the AppImage, not its temporary mount.
#[cfg(target_os = "linux")]
fn appimage(exe: &std::path::Path) -> std::io::Result<Option<std::path::PathBuf>> {
    if !std::env::var_os("APPDIR").is_some_and(|dir| exe.starts_with(dir)) {
        return Ok(None);
    }
    let image = std::env::var_os("APPIMAGE")
        .ok_or_else(|| std::io::Error::other("Missing AppImage path"))?;
    std::fs::canonicalize(image).map(Some)
}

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
    let autostart = std::env::args_os().skip(1).any(|arg| arg == "--autostart");
    let resume = update::Resume::take();
    let handoff = update::restart_dir();
    let dir = UI_SMOKE.get().cloned().unwrap_or_else(instance::directory);
    let Some(_instance) =
        instance::acquire(&dir, handoff.is_some()).expect("lock Fleetop instance")
    else {
        if autostart {
            return;
        }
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
    let application = gpui_kit::application();
    #[cfg(target_os = "macos")]
    application.on_reopen(move |_| {
        // Finder and the Dock can reopen the app without starting a second process.
        let _ = instance::show(&dir);
    });
    application
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            let background = autostart || resume.background;
            cx.set_quit_mode(if background {
                gpui_kit::QuitMode::Explicit
            } else {
                gpui_kit::QuitMode::LastWindowClosed
            });
            let path = UI_SMOKE
                .get()
                .cloned()
                .or_else(dirs::config_dir)
                .map(|dir| dir.join("Fleetop/layout.json"));
            let layout = settings::Layout::open(path);
            if autostart && !autostart::allows_autostart(&layout) {
                cx.quit();
                return;
            }
            let options = app::window::options(&layout, None, cx);
            let build = move |window: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
                cx.new(|cx| app::Fleetop::new(layout, resume, window, cx))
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
                if let Some(work) = handoff {
                    update::window_opened(work);
                }
                if UI_SMOKE.get().is_none()
                    || std::env::args_os()
                        .nth(2)
                        .is_some_and(|arg| arg == "--tray")
                {
                    let result = tray::run(view.clone(), relaunches, autostart, cx).await;
                    if result.is_err() && autostart {
                        cx.update(|cx| cx.quit());
                    } else if result.is_err() && background {
                        // Without a tray, only a window can bring the app back.
                        app::window::show(&view, cx).await;
                        cx.update(|cx| {
                            cx.set_quit_mode(gpui_kit::QuitMode::LastWindowClosed);
                            if !view.read(cx).main.open(cx) {
                                cx.quit();
                            }
                        });
                    }
                    result?;
                }
                anyhow::Ok(())
            })
            .detach_and_log_err(cx);
            if !background {
                cx.activate(true);
            }
        });
}
