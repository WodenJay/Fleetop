//! The main window: where it is, where it belongs, and how it closes and comes back.
//!
//! Only a handoff to Peek keeps the session alive after removing the Main window.

use super::Fleetop;
#[cfg(windows)]
use crate::peek::native::Native;
use crate::settings::Layout;
use anyhow::Context as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext, AsyncApp, Bounds, Context, DisplayId, EmptyView, Entity,
    Pixels, Point, Size, Task, Window, WindowBackgroundAppearance, WindowBounds, WindowKind,
    WindowOptions, component::TitleBar, px, size,
};

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(remote = "WindowBounds")]
enum SavedBounds {
    Windowed(Bounds<Pixels>),
    Maximized(Bounds<Pixels>),
    Fullscreen(Bounds<Pixels>),
}

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
pub(crate) struct Placement {
    #[serde(with = "SavedBounds")]
    pub bounds: WindowBounds,
    pub display: Option<u64>,
}

impl Placement {
    pub fn capture(window: &Window, cx: &App) -> Self {
        Self {
            bounds: state(window),
            display: window.display(cx).map(|display| display.id().into()),
        }
    }
}

pub struct MainWindow {
    /// Stays after its window is gone. Updating it then fails.
    handle: AnyWindowHandle,
    last: Option<Placement>,
}

impl MainWindow {
    pub(super) fn new(window: &Window) -> Self {
        Self {
            handle: window.window_handle(),
            last: None,
        }
    }

    pub fn handle(&self) -> AnyWindowHandle {
        self.handle
    }

    pub fn is(&self, window: &Window) -> bool {
        self.handle == window.window_handle()
    }

    pub fn open(&self, cx: &App) -> bool {
        cx.windows().contains(&self.handle)
    }

    /// Where the window opens when it is gone.
    pub fn launch_bounds(&self, layout: &Layout, cx: &App) -> (Option<DisplayId>, WindowBounds) {
        launch_bounds(layout, self.last, cx)
    }

    /// Remembers the bounds for the next launch. `target` is the size an animation ends
    /// at. Returns whether `layout` needs saving.
    fn remember(
        &mut self,
        mut state: WindowBounds,
        target: Option<Size<Pixels>>,
        layout: &mut Layout,
    ) -> bool {
        // Native resize can complete after the final animation frame.
        if let (WindowBounds::Windowed(bounds), Some(size)) = (&mut state, target) {
            bounds.size = size;
        }
        self.last = Some(Placement {
            bounds: state,
            display: self.last.and_then(|last| last.display),
        });
        layout.remember_windowed_size(state) || target.is_some()
    }
}

impl Fleetop {
    pub(super) fn watch_close(window: &Window, cx: &Context<Self>) {
        let view = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            view.update(cx, |app, cx| app.closing(window, cx))
                .unwrap_or(true)
        });
    }

    fn reattach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.main.handle = window.window_handle();
        crate::ui::theme::restyle(&self.layout, window, cx);
        Self::watch_close(window, cx);
        self.reopen_settings(window, cx);
    }

    /// Toggle away and custom close buttons follow the native close policy.
    pub fn hide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing(window, cx) {
            window.remove_window();
        }
    }

    fn closing(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.layout.incompatible.is_some() {
            return self.quit_disconnected(window, cx);
        }
        if !self.prepare_close(window, cx) {
            return false;
        }
        cx.quit();
        true
    }

    pub fn handoff_to_peek(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.prepare_close(window, cx) {
            window.remove_window();
        }
    }

    fn prepare_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.finish_note(cx) {
            return false;
        }
        self.save_window_size(window);
        self.main.last = Some(Placement::capture(window, cx));
        self.suspend_settings(window, cx);
        true
    }

    pub fn save_window_size(&mut self, window: &Window) {
        self.save_window_bounds(window, None);
    }

    /// Gives the closed main window the size it opens at next.
    pub fn save_closed_bounds(&mut self, state: WindowBounds, target: Size<Pixels>) {
        if self.main.remember(state, Some(target), &mut self.layout) {
            self.layout.save();
        }
    }

    pub fn save_window_bounds(&mut self, window: &Window, target: Option<Size<Pixels>>) {
        if self.main.remember(state(window), target, &mut self.layout) {
            self.layout.save();
        }
    }
}

fn activate(handle: AnyWindowHandle, cx: &mut AsyncApp) -> anyhow::Result<()> {
    #[cfg(windows)]
    handle
        .update(cx, |_, window, _| Native::of(window))??
        .activate();
    #[cfg(not(windows))]
    handle.update(cx, |_, window, cx| {
        if crate::UI_SMOKE.get().is_none() {
            cx.activate(true);
            window.activate_window();
        }
    })?;
    Ok(())
}

/// Brings the main window to the front, and opens it again if it is gone.
pub async fn show(view: &Entity<Fleetop>, cx: &mut AsyncApp) {
    let window = cx.update(|cx| view.read(cx).main.handle);
    if activate(window, cx).is_ok() {
        return;
    }
    let view = view.clone();
    let opening = cx.update(|cx| {
        let app = view.read(cx);
        let options = options(&app.layout, app.main.last, cx);
        open(options, cx, move |window, cx| {
            view.update(cx, |app, cx| app.reattach(window, cx));
            view
        })
    });
    if let Err(error) = opening.await {
        eprintln!("Cannot restore Fleetop: {error:#}");
    }
}

/// Builds the app for a start in the background, without showing its window.
/// Editors need some window to be made in, so this opens one and drops it again.
pub fn open_background(
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<Fleetop> + 'static,
) -> Task<anyhow::Result<Entity<Fleetop>>> {
    let options = WindowOptions {
        // X11 maps every new window, so this one must have nothing to see.
        kind: WindowKind::PopUp,
        window_background: WindowBackgroundAppearance::Transparent,
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            Point::default(),
            size(px(1.), px(1.)),
        ))),
        titlebar: None,
        focus: false,
        show: false,
        ..TitleBar::window_options()
    };
    let built = std::rc::Rc::new(std::cell::RefCell::new(None));
    let opening = cx.open_window(options, {
        let built = built.clone();
        move |window, cx| {
            *built.borrow_mut() = Some(build(window, cx));
            cx.new(|_| EmptyView)
        }
    });
    cx.spawn(async move |cx| {
        opening
            .await?
            .update(cx, |_, window, _| window.remove_window())?;
        built.take().context("Fleetop was not built")
    })
}

pub fn open(
    options: WindowOptions,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<Fleetop> + 'static,
) -> Task<anyhow::Result<(AnyWindowHandle, Entity<Fleetop>)>> {
    #[cfg(windows)]
    let parked = crate::UI_SMOKE
        .get()
        .and(options.window_bounds)
        .map(|bounds| bounds.get_bounds().size);
    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        window.set_window_title("Fleetop");
        build(window, cx)
    });
    cx.spawn(async move |cx| {
        let opened = opening.await?;
        // Initial focus alone may leave a recreated window behind another app.
        activate(opened.0, cx)?;
        #[cfg(windows)]
        if let Some(size) = parked {
            let (native, size) = opened.0.update(cx, |_, window, _| {
                let size = size.to_device_pixels(window.scale_factor());
                Native::of(window).map(|native| (native, size))
            })??;
            native.park(size);
        }
        Ok(opened)
    })
}

pub fn options(layout: &Layout, last: Option<Placement>, cx: &App) -> WindowOptions {
    let (display_id, bounds) = launch_bounds(layout, last, cx);
    WindowOptions {
        // On macOS activation also shows the window. The Windows harness
        // must move it offscreen before showing it without focus.
        show: !cfg!(target_os = "macos") && (crate::UI_SMOKE.get().is_none() || crate::ci_smoke()),
        focus: crate::UI_SMOKE.get().is_none(),
        window_bounds: Some(bounds),
        display_id,
        // No window_min_size: a tile may be resized freely.
        app_id: Some("fleetop".into()),
        #[cfg(target_os = "linux")]
        icon: Some(
            image::load_from_memory(include_bytes!("../../assets/icon.png"))
                .expect("decode Fleetop window icon")
                .into_rgba8()
                .into(),
        ),
        ..TitleBar::window_options()
    }
}

fn launch_bounds(
    layout: &Layout,
    last: Option<Placement>,
    cx: &App,
) -> (Option<DisplayId>, WindowBounds) {
    layout.launch_bounds(
        last.map(|p| p.bounds),
        last.and_then(|p| p.display.map(DisplayId::from)),
        cx.displays().iter().map(|d| (d.id(), d.bounds())),
        |size| Bounds::centered(None, size, cx),
    )
}

pub fn state(window: &Window) -> WindowBounds {
    // Some backends report Windowed while zoomed. Keep the native restore bounds,
    // not the size of the entire screen, when correcting the state.
    let state = window.window_bounds();
    if window.is_fullscreen() || window.is_simple_fullscreen() {
        WindowBounds::Fullscreen(state.get_bounds())
    } else if window.is_maximized() {
        WindowBounds::Maximized(state.get_bounds())
    } else {
        state
    }
}

#[cfg(test)]
mod tests {
    use super::MainWindow;
    use crate::settings::Layout;
    use gpui_kit::{Bounds, WindowBounds::*, WindowHandle, WindowId, point, px, size};

    #[test]
    fn an_animation_saves_the_size_it_ends_at() {
        let mut main = MainWindow {
            handle: WindowHandle::<gpui_kit::EmptyView>::new(WindowId::from(1)).into(),
            last: None,
        };
        let shown = Bounds::new(point(px(360.), px(12.)), size(px(1200.), px(700.)));
        let target = size(px(1200.), px(400.));
        assert!(main.remember(Windowed(shown), Some(target), &mut Layout::default()));
        assert_eq!(
            main.last.map(|p| p.bounds),
            Some(Windowed(Bounds::new(shown.origin, target)))
        );
    }
}
