#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod app;
mod model;
mod monitor;
#[cfg(test)]
mod samples;
mod settings;
mod ssh;
mod ui;
mod update;

use gpui_kit::{
    AppContext, Bounds, TaskExt, WindowBounds, WindowOptions, component::TitleBar, px, size,
};

fn main() {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--version")
    {
        println!("fleetop {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(|cx| {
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
                update::window_opened();
                anyhow::Ok(())
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
