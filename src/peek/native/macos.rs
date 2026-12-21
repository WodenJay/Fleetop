use super::{Screen, area, raw};
use anyhow::{Context, bail};
use global_hotkey::hotkey::Modifiers;
use gpui_kit::{Bounds, DevicePixels, Window, point};
use objc2::{MainThreadMarker, rc::Retained};
use objc2_app_kit::{
    NSEvent, NSEventModifierFlags, NSScreen, NSView, NSWindow, NSWindowAnimationBehavior,
};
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

    /// Makes the window ignore the pointer until `accept`. Its panel never takes the
    /// focus.
    pub fn make_stage(&self) -> anyhow::Result<()> {
        self.0.setAnimationBehavior(NSWindowAnimationBehavior::None);
        self.0.setIgnoresMouseEvents(true);
        // The stage draws its own; AppKit's would trace an earlier frame.
        self.0.setHasShadow(false);
        Ok(())
    }

    /// Lets the pointer reach the window only inside `area`, in window points. AppKit
    /// passes the pointer on everywhere or nowhere, so this must follow the pointer.
    pub fn accept(&self, area: Option<Bounds<DevicePixels>>) {
        let inside = area.is_some_and(|area| {
            let pointer = self.0.mouseLocationOutsideOfEventStream();
            // AppKit measures upwards from the bottom of the window.
            let y = self.0.frame().size.height - pointer.y;
            let point = point(DevicePixels(pointer.x as i32), DevicePixels(y as i32));
            area.contains(&point)
        });
        if self.0.ignoresMouseEvents() == inside {
            self.0.setIgnoresMouseEvents(!inside);
        }
    }

    pub fn prepare_handoff(&self) -> Option<Bounds<DevicePixels>> {
        if !self.0.isVisible() || self.0.isMiniaturized() {
            return None;
        }
        self.0.setAnimationBehavior(NSWindowAnimationBehavior::None);
        Some(flip(self.0.frame(), primary_height().ok()?))
    }

    /// Shows the window at `at` without focusing it.
    pub fn show(&self, at: Bounds<DevicePixels>) {
        if let Ok(height) = primary_height() {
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

/// Whether all of `modifiers` are down.
pub fn holds(modifiers: Modifiers) -> bool {
    let down = NSEvent::modifierFlags_class();
    [
        (Modifiers::CONTROL, NSEventModifierFlags::Control),
        (Modifiers::ALT, NSEventModifierFlags::Option),
        (Modifiers::SHIFT, NSEventModifierFlags::Shift),
        (Modifiers::META, NSEventModifierFlags::Command),
    ]
    .iter()
    .all(|&(modifier, flag)| down.contains(flag) || !modifiers.contains(modifier))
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
