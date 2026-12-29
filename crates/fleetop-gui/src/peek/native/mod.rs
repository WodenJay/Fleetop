//! What GPUI cannot do: place, show and hide windows without focus, and tell which
//! modifier keys are down while another app has the focus.
//!
//! Every call may re-enter GPUI through window callbacks, so make them only while
//! no GPUI context is borrowed, e.g. between the awaits of a foreground task.
//! Desktop coordinates are physical pixels, except on macOS where they are points.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(windows)]
mod taskbar;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as platform;
#[cfg(target_os = "linux")]
mod x11;
#[cfg(target_os = "linux")]
use x11 as platform;

#[cfg(windows)]
pub use platform::run_due_timers;
pub use platform::{Native, holds};

use gpui_kit::{Bounds, DevicePixels, DisplayId, Pixels, Window, point, size};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

pub struct Screen {
    /// The part of the screen outside of taskbars and menu bars.
    pub work: Bounds<DevicePixels>,
    /// Desktop units per logical pixel.
    pub scale: f32,
}

/// Where a main window that opens at `bounds` of `display` will be, and the desktop units
/// per logical pixel there. Without a display that is the primary one.
pub fn home(
    display: Option<DisplayId>,
    bounds: Bounds<Pixels>,
    scale: f32,
) -> (Bounds<DevicePixels>, f32) {
    #[cfg(windows)]
    let (bounds, scale) = platform::home(display, bounds, scale);
    #[cfg(not(windows))]
    let _ = display;
    (bounds.to_device_pixels(scale), scale)
}

fn raw(window: &Window) -> anyhow::Result<RawWindowHandle> {
    match HasWindowHandle::window_handle(window) {
        Ok(handle) => Ok(handle.as_raw()),
        Err(error) => anyhow::bail!("No native window: {error}"),
    }
}

fn area(x: i32, y: i32, width: i32, height: i32) -> Bounds<DevicePixels> {
    Bounds::new(
        point(DevicePixels(x), DevicePixels(y)),
        size(DevicePixels(width), DevicePixels(height)),
    )
}
