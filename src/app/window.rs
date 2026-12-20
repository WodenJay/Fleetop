//! The main window: where it is, where it belongs, and how it closes and comes back.
//!
//! The app outlives its window. Hiding to the tray either removes the window, so that
//! showing it opens another one, or keeps it natively hidden for the next peek.

use super::Fleetop;
use crate::{
    peek::native::Native,
    settings::{CloseAction, Layout},
};
use gpui_kit::{
    AnyWindowHandle, App, AsyncApp, Bounds, Context, DisplayId, Entity, Pixels, Size, Task, Window,
    WindowBounds, WindowOptions, component::TitleBar,
};

pub struct MainWindow {
    /// Stays after its window is gone. Updating it then fails.
    handle: AnyWindowHandle,
    /// The window exists but is natively hidden.
    hidden: bool,
    last: Option<WindowBounds>,
    /// Bounds that came from pinning a peek, and those the user last chose.
    placed: Option<(Bounds<Pixels>, Bounds<Pixels>)>,
}

impl MainWindow {
    pub(super) fn new(window: &Window) -> Self {
        Self {
            handle: window.window_handle(),
            hidden: false,
            last: None,
            placed: None,
        }
    }

    /// Takes over a newly opened window. The place of a pin went away with the old one.
    fn attach(&mut self, window: &Window) {
        *self = Self {
            last: self.last,
            ..Self::new(window)
        };
    }

    pub fn handle(&self) -> AnyWindowHandle {
        self.handle
    }

    pub fn is(&self, window: &Window) -> bool {
        self.handle == window.window_handle()
    }

    pub fn hidden(&self) -> bool {
        self.hidden
    }

    pub fn set_hidden(&mut self, hidden: bool) {
        self.hidden = hidden;
    }

    /// Gives up a window that was kept hidden. The caller removes it.
    pub fn abandon(&mut self) -> Option<AnyWindowHandle> {
        std::mem::take(&mut self.hidden).then_some(self.handle)
    }

    /// Where the window opens, or would if it were not open already.
    pub fn launch_bounds(&self, layout: &Layout, cx: &App) -> (Option<DisplayId>, WindowBounds) {
        launch_bounds(layout, self.last, cx)
    }

    /// Remembers that a pin, not the user, put the window where it is.
    pub fn pin(&mut self, window: &Window, layout: &Layout, cx: &App) {
        let (_, chosen) = self.launch_bounds(layout, cx);
        self.placed = Some((state(window).get_bounds(), chosen.get_bounds()));
    }

    /// The bounds the user chose, whatever a pin did to the window.
    pub fn bounds(&self, window: &Window) -> WindowBounds {
        self.chosen(state(window))
    }

    /// `state` without what pinning chose: the user may have changed only the size.
    fn chosen(&self, mut state: WindowBounds) -> WindowBounds {
        if let Some((placed, chosen)) = self.placed {
            let (WindowBounds::Windowed(bounds)
            | WindowBounds::Maximized(bounds)
            | WindowBounds::Fullscreen(bounds)) = &mut state;
            if bounds.origin == placed.origin {
                bounds.origin = chosen.origin;
            }
            if bounds.size == placed.size {
                bounds.size = chosen.size;
            }
        }
        state
    }

    /// Whether the window's bounds say nothing about where the user wants it.
    fn borrowed(&self, current: Bounds<Pixels>) -> bool {
        self.hidden || self.placed.is_some_and(|(placed, _)| placed == current)
    }

    /// Remembers the bounds for the next launch. `target` is the size an animation ends
    /// at. Returns whether `layout` needs saving.
    fn remember(
        &mut self,
        current: WindowBounds,
        target: Option<Size<Pixels>>,
        layout: &mut Layout,
    ) -> bool {
        if target.is_none() && self.borrowed(current.get_bounds()) {
            return false;
        }
        let mut state = self.chosen(current);
        // Native resize can complete after the final animation frame.
        if let (WindowBounds::Windowed(bounds), Some(size)) = (&mut state, target) {
            bounds.size = size;
        }
        self.last = Some(state);
        layout.remember_windowed_size(state) || target.is_some()
    }
}

impl Fleetop {
    pub(super) fn watch_close(window: &Window, cx: &Context<Self>) {
        let view = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            view.update(cx, |app, cx| app.close(window, cx))
                .unwrap_or(true)
        });
    }

    fn reattach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.main.attach(window);
        crate::ui::theme::restyle(&self.layout, window, cx);
        Self::watch_close(window, cx);
        self.reopen_settings(window, cx);
    }

    /// Hides the main window to the tray, or quits.
    pub fn hide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.close(window, cx) {
            window.remove_window();
        }
    }

    /// Returns whether the native window must go too, rather than wait for the next peek.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.closing(window, cx);
        self.peek.reset();
        // AppKit cannot hide a window that has a fullscreen space of its own.
        if !self.peeks() || window.is_fullscreen() {
            return true;
        }
        let Ok(native) = Native::of(window) else {
            return true;
        };
        self.main.hidden = true;
        cx.spawn(async move |_, _| native.hide()).detach();
        false
    }

    /// What closing needs while the window is still there.
    /// Without a tray the app quits anyway once its last window closes.
    pub fn closing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_window_size(window);
        self.suspend_settings(window, cx);
        if self.layout.close == CloseAction::Quit {
            cx.quit();
        }
    }

    pub fn save_window_size(&mut self, window: &Window) {
        self.save_window_bounds(window, None);
    }

    pub fn save_window_bounds(&mut self, window: &Window, target: Option<Size<Pixels>>) {
        if self.main.remember(state(window), target, &mut self.layout) {
            self.layout.save();
        }
    }
}

/// Brings the main window to the front, and opens it again if it is gone.
pub async fn show(view: &Entity<Fleetop>, cx: &mut AsyncApp) {
    let window = cx.update(|cx| {
        cx.activate(true);
        view.read(cx).main.handle
    });
    if window
        .update(cx, |_, window, _| {
            // The UI harness reuses the open window without taking the foreground.
            if crate::UI_SMOKE.get().is_none() {
                window.activate_window();
            }
        })
        .is_ok()
    {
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

pub fn open(
    options: WindowOptions,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<Fleetop> + 'static,
) -> Task<anyhow::Result<(AnyWindowHandle, Entity<Fleetop>)>> {
    gpui_kit::open_window(options, cx, move |window, cx| {
        window.set_window_title("Fleetop");
        park(window);
        build(window, cx)
    })
}

pub fn options(layout: &Layout, last: Option<WindowBounds>, cx: &App) -> WindowOptions {
    let (display_id, bounds) = launch_bounds(layout, last, cx);
    WindowOptions {
        // The UI harness must not take the foreground from the desktop.
        focus: crate::UI_SMOKE.get().is_none(),
        window_bounds: Some(bounds),
        display_id,
        // No window_min_size: a tile may be resized freely.
        app_id: Some("fleetop".into()),
        #[cfg(target_os = "linux")]
        icon: Some(
            image::load_from_memory(include_bytes!("../../docs/assets/icon.png"))
                .expect("decode Fleetop window icon")
                .into_rgba8()
                .into(),
        ),
        ..TitleBar::window_options()
    }
}

fn launch_bounds(
    layout: &Layout,
    last: Option<WindowBounds>,
    cx: &App,
) -> (Option<DisplayId>, WindowBounds) {
    layout.launch_bounds(
        last,
        cx.displays().iter().map(|d| (d.id(), d.bounds())),
        |size| Bounds::centered(None, size, cx),
    )
}

fn state(window: &Window) -> WindowBounds {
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

/// Moves a UI harness window off every display before it first shows, so it never
/// covers the desktop or meets the real pointer. GPUI replaces off-display launch
/// bounds, so this runs after creation. The harness drives it by window messages.
fn park(window: &Window) {
    #[cfg(windows)]
    if crate::UI_SMOKE.get().is_some() {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetSystemMetrics, SM_XVIRTUALSCREEN, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
            SetWindowPos,
        };
        let handle = HasWindowHandle::window_handle(window).expect("UI smoke window handle");
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            unreachable!("Windows window handle");
        };
        // SAFETY: plain Win32 calls on this live window.
        unsafe {
            let x = GetSystemMetrics(SM_XVIRTUALSCREEN) - 8000;
            let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
            SetWindowPos(
                handle.hwnd.get() as _,
                std::ptr::null_mut(),
                x,
                0,
                0,
                0,
                flags,
            );
        }
    }
    #[cfg(not(windows))]
    let _ = window;
}

#[cfg(test)]
mod tests {
    use super::MainWindow;
    use crate::settings::Layout;
    use gpui_kit::{
        AnyWindowHandle, Bounds, WindowBounds::*, WindowHandle, WindowId, point, px, size,
    };

    fn main() -> MainWindow {
        let handle: AnyWindowHandle =
            WindowHandle::<gpui_kit::EmptyView>::new(WindowId::from(1)).into();
        MainWindow {
            handle,
            hidden: false,
            last: None,
            placed: None,
        }
    }

    #[test]
    fn pinning_does_not_replace_the_bounds_the_user_chose() {
        let mut layout = Layout::default();
        let chosen = Bounds::new(point(px(40.), px(300.)), size(px(1200.), px(900.)));
        let placed = Bounds::new(point(px(360.), px(12.)), size(px(1200.), px(700.)));
        let mut main = main();
        main.remember(Windowed(chosen), None, &mut layout);
        main.placed = Some((placed, chosen));
        assert!(!main.remember(Windowed(placed), None, &mut layout));
        assert_eq!(main.last, Some(Windowed(chosen)));

        let resized = Bounds::new(placed.origin, size(px(800.), px(600.)));
        assert!(main.remember(Windowed(resized), None, &mut layout));
        assert_eq!(
            main.last,
            Some(Windowed(Bounds::new(chosen.origin, resized.size)))
        );

        let dragged = Bounds::new(point(px(5.), px(6.)), placed.size);
        assert!(main.remember(Windowed(dragged), None, &mut layout));
        assert_eq!(
            main.last,
            Some(Windowed(Bounds::new(dragged.origin, chosen.size)))
        );
    }

    #[test]
    fn a_hidden_window_keeps_the_bounds_it_was_hidden_with() {
        let mut layout = Layout::default();
        let shown = Bounds::new(point(px(40.), px(300.)), size(px(1200.), px(900.)));
        let offscreen = Bounds::new(point(px(-9000.), px(0.)), shown.size);
        let mut main = main();
        assert!(main.remember(Windowed(shown), None, &mut layout));
        main.hidden = true;
        assert!(!main.remember(Windowed(offscreen), None, &mut layout));
        assert_eq!(main.last, Some(Windowed(shown)));
        assert!(main.abandon().is_some());
        assert!(main.abandon().is_none());
    }

    #[test]
    fn an_animation_saves_the_size_it_ends_at_even_when_pinned() {
        let mut layout = Layout::default();
        let placed = Bounds::new(point(px(360.), px(12.)), size(px(1200.), px(700.)));
        let mut main = main();
        main.placed = Some((placed, placed));
        let target = size(px(1200.), px(400.));
        assert!(main.remember(Windowed(placed), Some(target), &mut layout));
        assert_eq!(
            main.last,
            Some(Windowed(Bounds::new(placed.origin, target)))
        );
    }
}
