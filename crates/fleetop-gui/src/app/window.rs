//! The main window: where it is, where it belongs, and how it closes and comes back.
//!
//! Only a handoff to Peek keeps the session alive after removing the Main window.

use super::Fleetop;
use crate::peek::native;
#[cfg(windows)]
use crate::peek::native::Native;
use crate::settings::Layout;
use anyhow::Context as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext, AsyncApp, Bounds, Context, DevicePixels, DisplayId,
    EmptyView, Entity, Pixels, Point, Task, Window, WindowBackgroundAppearance, WindowBounds,
    WindowKind, WindowOptions, component::TitleBar, px, size,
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
    /// Where the desktop showed its content before a peek took over, and at what scale.
    shown: Option<(Bounds<DevicePixels>, f32)>,
}

impl MainWindow {
    pub(super) fn new(window: &Window) -> Self {
        Self {
            handle: window.window_handle(),
            last: None,
            shown: None,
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

    /// Notes where the window is as a peek opens, and where it is `shown` or, if minimized,
    /// maximizes to.
    pub fn left_at(&mut self, at: Placement, shown: Option<(Bounds<DevicePixels>, f32)>) {
        self.last = Some(at);
        self.shown = shown;
    }

    /// Where on the desktop the window comes back, and the desktop units per logical
    /// pixel there. `scale` is a guess for platforms that cannot tell them apart.
    pub fn home(&self, layout: &Layout, scale: f32, cx: &App) -> (Bounds<DevicePixels>, f32) {
        let (display, state) = launch_bounds(layout, self.last, cx);
        // Its display may have been unplugged since.
        self.shown
            .filter(|_| display.is_some())
            .unwrap_or_else(|| native::home(display, state.get_bounds(), scale))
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
        self.focus_detail(window, cx);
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

    /// Returns whether the window could close.
    pub fn handoff_to_peek(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let closes = self.prepare_close(window, cx);
        if closes {
            window.remove_window();
        }
        closes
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
        if self.layout.remember_windowed_size(state(window)) {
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
    // Win32 reports SW_SHOWMINIMIZED even when restoring will maximize.
    #[cfg(windows)]
    if Native::of(window).is_ok_and(|native| native.restores_maximized().is_some()) {
        return WindowBounds::Maximized(state.get_bounds());
    }
    if window.is_fullscreen() || window.is_simple_fullscreen() {
        WindowBounds::Fullscreen(state.get_bounds())
    } else if window.is_maximized() {
        WindowBounds::Maximized(state.get_bounds())
    } else {
        state
    }
}
