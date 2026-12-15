#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod app;
mod model;
mod monitor;
#[cfg(test)]
mod samples;
mod settings;
mod ssh;
mod ui;

use gpui_kit::{
    AppContext, Bounds, TaskExt, WindowBounds, WindowOptions,
    component::{Theme, ThemeMode, TitleBar},
    px, size,
};

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(|cx| {
            gpui_kit::init(cx);
            Theme::change(ThemeMode::Dark, None, cx);
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1280.), px(800.)),
                    cx,
                ))),
                window_min_size: Some(size(px(440.), px(320.))),
                ..TitleBar::window_options()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                window.set_window_title("Fleetop");
                cx.new(|cx| app::Fleetop::new(window, cx))
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
