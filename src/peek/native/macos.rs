use super::{Screen, area, raw};
use anyhow::{Context, bail};
use gpui_kit::{Bounds, DevicePixels, Window};
use objc2::{MainThreadMarker, rc::Retained};
use objc2_app_kit::{NSEvent, NSScreen, NSView, NSWindow, NSWindowAnimationBehavior};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use raw_window_handle::RawWindowHandle;

#[derive(Clone)]
pub struct Native(Retained<NSWindow>);

impl Native {
    pub fn of(window: &Window) -> anyhow::Result<Self> {
        let RawWindowHandle::AppKit(handle) = raw(window)? else {
            bail!("Not an AppKit window");
        };
        // SAFETY: GPUI hands out the live content view of this window.
        let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        Ok(Self(view.window().context("view has no window")?))
    }

    /// Makes the window ignore the pointer. Its panel never takes the focus.
    pub fn make_stage(&self) -> anyhow::Result<()> {
        self.animate(false);
        self.0.setIgnoresMouseEvents(true);
        // The stage draws its own; AppKit's would trace an earlier frame.
        self.0.setHasShadow(false);
        Ok(())
    }

    /// Whether the system animates showing and hiding this window.
    pub fn animate(&self, on: bool) {
        self.0.setAnimationBehavior(if on {
            NSWindowAnimationBehavior::Default
        } else {
            NSWindowAnimationBehavior::None
        });
    }

    /// The content area on the desktop.
    pub fn bounds(&self) -> anyhow::Result<Bounds<DevicePixels>> {
        Ok(flip(self.0.frame(), primary_height()?))
    }

    pub fn screen(&self, _: f32) -> anyhow::Result<Screen> {
        screen(&*self.0.screen().context("window is off every screen")?)
    }

    /// Shows the window without focusing it, optionally elsewhere.
    pub fn show(&self, at: Option<Bounds<DevicePixels>>) {
        if let (Some(at), Ok(height)) = (at, primary_height()) {
            let size = NSSize::new(at.size.width.0.into(), at.size.height.0.into());
            let origin = NSPoint::new(at.left().0.into(), height - f64::from(at.bottom().0));
            self.0.setFrame_display(NSRect::new(origin, size), true);
        }
        // AppKit drops redraw requests of hidden windows.
        if let Some(view) = self.0.contentView() {
            view.setNeedsDisplay(true);
        }
        self.0.orderFrontRegardless();
    }

    pub fn hide(&self) {
        self.0.orderOut(None);
    }
}

impl Screen {
    /// The screen under the pointer.
    pub fn at_pointer(_: f32) -> anyhow::Result<Self> {
        let pointer = NSEvent::mouseLocation();
        let screens = NSScreen::screens(main_thread()?);
        let under = screens.iter().find(|screen| {
            let frame = screen.frame();
            (frame.origin.x..frame.origin.x + frame.size.width).contains(&pointer.x)
                // The top row of a screen reports its upper edge.
                && pointer.y > frame.origin.y
                && pointer.y <= frame.origin.y + frame.size.height
        });
        screen(
            &*under
                .or_else(|| screens.firstObject())
                .context("no screen")?,
        )
    }
}

fn screen(screen: &NSScreen) -> anyhow::Result<Screen> {
    Ok(Screen {
        work: flip(screen.visibleFrame(), primary_height()?),
        scale: 1.,
    })
}

fn main_thread() -> anyhow::Result<MainThreadMarker> {
    MainThreadMarker::new().context("not on the main thread")
}

/// AppKit measures upwards from the bottom of the first screen.
fn primary_height() -> anyhow::Result<f64> {
    let screens = NSScreen::screens(main_thread()?);
    Ok(screens
        .firstObject()
        .context("no screen")?
        .frame()
        .size
        .height)
}

fn flip(frame: NSRect, height: f64) -> Bounds<DevicePixels> {
    area(
        frame.origin.x.round() as i32,
        (height - frame.origin.y - frame.size.height).round() as i32,
        frame.size.width.round() as i32,
        frame.size.height.round() as i32,
    )
}
