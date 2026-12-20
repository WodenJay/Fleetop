use super::{Screen, area, raw};
use anyhow::{Context, bail};
use gpui_kit::{Bounds, DevicePixels, Size, Window};
use raw_window_handle::RawWindowHandle;
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::{
        Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute},
        Gdi::{
            ClientToScreen, GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO,
            MonitorFromPoint, MonitorFromWindow,
        },
    },
    UI::{
        HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
        WindowsAndMessaging::{
            GWL_EXSTYLE, GWL_STYLE, GetClientRect, GetCursorPos, GetSystemMetrics,
            GetWindowLongPtrW, GetWindowPlacement, GetWindowRect, IsIconic, IsZoomed, LWA_ALPHA,
            SM_XVIRTUALSCREEN, SW_HIDE, SW_SHOWNA, SW_SHOWNOACTIVATE, SWP_FRAMECHANGED,
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetLayeredWindowAttributes,
            SetWindowLongPtrW, SetWindowPlacement, SetWindowPos, ShowWindow, WINDOWPLACEMENT,
            WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TRANSPARENT, WS_POPUP,
        },
    },
};

#[derive(Clone)]
pub struct Native(HWND);

// SAFETY, for every block below: plain Win32 calls with valid out pointers. A window
// that is already gone makes them fail without side effects.
impl Native {
    pub fn of(window: &Window) -> anyhow::Result<Self> {
        match raw(window)? {
            RawWindowHandle::Win32(handle) => Ok(Self(handle.hwnd.get() as _)),
            _ => bail!("Not a Win32 window"),
        }
    }

    /// Makes the window ignore the pointer and never take the focus.
    pub fn make_stage(&self) -> anyhow::Result<()> {
        self.animate(false);
        // Only a layered window passes the pointer on to other processes.
        let style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;
        unsafe {
            let old = GetWindowLongPtrW(self.0, GWL_EXSTYLE);
            SetWindowLongPtrW(self.0, GWL_EXSTYLE, old | style as isize);
            // Windows gives a window without WS_POPUP a caption, and with it a shadow
            // around the transparent stage.
            SetWindowLongPtrW(self.0, GWL_STYLE, WS_POPUP as isize);
            SetWindowPos(
                self.0,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            if SetLayeredWindowAttributes(self.0, 0, 255, LWA_ALPHA) == 0 {
                bail!(std::io::Error::last_os_error());
            }
        }
        Ok(())
    }

    /// Whether the system animates showing and hiding this window.
    pub fn animate(&self, on: bool) {
        let disabled = i32::from(!on);
        unsafe {
            DwmSetWindowAttribute(
                self.0,
                DWMWA_TRANSITIONS_FORCEDISABLED as u32,
                (&raw const disabled).cast(),
                size_of::<i32>() as u32,
            );
        }
    }

    /// The content area on the desktop.
    pub fn bounds(&self) -> anyhow::Result<Bounds<DevicePixels>> {
        let client = self.client().context("read window bounds")?;
        Ok(area(
            client.left,
            client.top,
            client.right - client.left,
            client.bottom - client.top,
        ))
    }

    fn client(&self) -> Option<RECT> {
        let mut client = RECT::default();
        let mut origin = POINT::default();
        unsafe {
            (GetClientRect(self.0, &mut client) != 0 && ClientToScreen(self.0, &mut origin) != 0)
                .then(|| RECT {
                    left: origin.x,
                    top: origin.y,
                    right: origin.x + client.right,
                    bottom: origin.y + client.bottom,
                })
        }
    }

    pub fn screen(&self, _: f32) -> anyhow::Result<Screen> {
        screen(unsafe { MonitorFromWindow(self.0, MONITOR_DEFAULTTONEAREST) })
    }

    /// Shows the window without focusing it, optionally as a normal window elsewhere.
    pub fn show(&self, at: Option<Bounds<DevicePixels>>) {
        let Some(at) = at else {
            unsafe { ShowWindow(self.0, SW_SHOWNA) };
            return;
        };
        unsafe {
            if IsZoomed(self.0) != 0 || IsIconic(self.0) != 0 {
                let mut placement = WINDOWPLACEMENT {
                    length: size_of::<WINDOWPLACEMENT>() as u32,
                    ..Default::default()
                };
                GetWindowPlacement(self.0, &mut placement);
                placement.showCmd = SW_SHOWNOACTIVATE as u32;
                // This already shows the window, so it must not appear at its old place.
                placement.rcNormalPosition = RECT {
                    left: at.left().0,
                    top: at.top().0,
                    right: at.right().0,
                    bottom: at.bottom().0,
                };
                SetWindowPlacement(self.0, &placement);
            }
        }
        self.place(at);
        unsafe { ShowWindow(self.0, SW_SHOWNA) };
    }

    fn place(&self, at: Bounds<DevicePixels>) {
        // Arriving on a screen with another DPI resizes the window and its frame.
        for _ in 0..2 {
            let mut outer = RECT::default();
            let Some(client) = self.client() else { return };
            unsafe {
                GetWindowRect(self.0, &mut outer);
                let left = client.left - outer.left;
                let top = client.top - outer.top;
                SetWindowPos(
                    self.0,
                    std::ptr::null_mut(),
                    at.left().0 - left,
                    at.top().0 - top,
                    at.size.width.0 + left + outer.right - client.right,
                    at.size.height.0 + top + outer.bottom - client.bottom,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
        }
    }

    /// Shows a UI harness window off every display, without a taskbar button, so it
    /// never disturbs the desktop. The harness drives it by window messages.
    pub fn park(&self, size: Size<DevicePixels>) {
        let left = unsafe {
            let old = GetWindowLongPtrW(self.0, GWL_EXSTYLE);
            let style = old & !(WS_EX_APPWINDOW as isize) | WS_EX_NOACTIVATE as isize;
            SetWindowLongPtrW(self.0, GWL_EXSTYLE, style);
            GetSystemMetrics(SM_XVIRTUALSCREEN) - 8000
        };
        self.show(Some(area(left, 0, size.width.0, size.height.0)));
    }

    pub fn hide(&self) {
        unsafe { ShowWindow(self.0, SW_HIDE) };
    }
}

impl Screen {
    /// The screen under the pointer.
    pub fn at_pointer(_: f32) -> anyhow::Result<Self> {
        let mut pointer = POINT::default();
        // SAFETY: plain Win32 calls with a valid out pointer.
        screen(unsafe {
            GetCursorPos(&mut pointer);
            MonitorFromPoint(pointer, MONITOR_DEFAULTTONEAREST)
        })
    }
}

fn screen(monitor: HMONITOR) -> anyhow::Result<Screen> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let (mut dpi, mut vertical) = (96, 96);
    // SAFETY: plain Win32 calls with valid out pointers.
    unsafe {
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            bail!("No monitor for the window");
        }
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut vertical);
    }
    let work = info.rcWork;
    Ok(Screen {
        work: area(
            work.left,
            work.top,
            work.right - work.left,
            work.bottom - work.top,
        ),
        scale: dpi as f32 / 96.,
    })
}
