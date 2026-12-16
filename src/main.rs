#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod app;
mod instance;
mod model;
mod monitor;
mod settings;
mod ssh;
#[cfg(test)]
mod test_support;
mod ui;
mod update;

use gpui_kit::{
    AppContext, Bounds, TaskExt, WindowBounds, WindowOptions, component::TitleBar, px, size,
};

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
        return;
    };
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1280.), px(800.)),
                    cx,
                ))),
                window_min_size: Some(size(px(440.), px(320.))),
                app_id: Some("fleetop".into()),
                #[cfg(target_os = "linux")]
                icon: Some(
                    image::load_from_memory(include_bytes!("../docs/assets/icon.png"))
                        .expect("decode Fleetop window icon")
                        .into_rgba8()
                        .into(),
                ),
                ..TitleBar::window_options()
            };
            let opening = gpui_kit::open_window(options, cx, |window, cx| {
                window.set_window_title("Fleetop");
                cx.new(|cx| app::Fleetop::new(window, cx))
            });
            cx.spawn(async move |_| {
                opening.await?;
                if let Some(work) = handoff {
                    update::window_opened(work);
                }
                anyhow::Ok(())
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
