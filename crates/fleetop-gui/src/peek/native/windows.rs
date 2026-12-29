use super::{Screen, area, raw, taskbar};
use anyhow::bail;
use global_hotkey::hotkey::Modifiers;
use gpui_kit::{Bounds, DevicePixels, DisplayId, Pixels, Size, Window, point, px};
use raw_window_handle::RawWindowHandle;
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::{
        Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute},
        Gdi::{
            ClientToScreen, GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST,
            MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint, MonitorFromWindow,
            ScreenToClient,
        },
    },
    UI::{
        HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
        },
        WindowsAndMessaging::{
            DispatchMessageW, GWL_EXSTYLE, GWL_STYLE, GetClientRect, GetCursorPos,
            GetForegroundWindow, GetSystemMetrics, GetWindowLongPtrW, GetWindowPlacement,
            GetWindowRect, IsIconic, IsWindowVisible, LWA_ALPHA, MSG, PM_REMOVE, PeekMessageW,
            SM_XVIRTUALSCREEN, SW_HIDE, SW_RESTORE, SW_SHOWNA, SWP_FRAMECHANGED, SWP_NOACTIVATE,
            SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow, SetLayeredWindowAttributes,
            SetWindowLongPtrW, SetWindowPos, ShowWindow, WINDOWPLACEMENT, WM_TIMER,
            WPF_RESTORETOMAXIMIZED, WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
            WS_EX_TRANSPARENT, WS_POPUP,
        },
    },
};

#[derive(Clone)]
pub struct Native(HWND);

impl Native {
    pub fn of(window: &Window) -> anyhow::Result<Self> {
        match raw(window)? {
            RawWindowHandle::Win32(handle) => Ok(Self(handle.hwnd.get() as _)),
            _ => bail!("Not a Win32 window"),
        }
    }

    pub fn focused(&self) -> bool {
        let (minimized, foreground) = if let Some(root) = crate::UI_SMOKE.get() {
            let state = std::fs::read_to_string(root.join("foreground.txt")).unwrap_or_default();
            (
                state.trim() == "minimized",
                state.trim() != "inactive" && !state.is_empty(),
            )
        } else {
            // SAFETY: Win32 queries the GPUI handle; the foreground HWND is only compared.
            unsafe { (IsIconic(self.0) != 0, GetForegroundWindow() == self.0) }
        };
        !minimized && foreground
    }

    // GPUI's Windows backend sends a global Alt keystroke to get foreground
    // access. Request it directly so other apps never receive synthetic input.
    pub fn activate(&self) {
        if let Some(root) = crate::UI_SMOKE.get() {
            use std::io::Write;
            let mut log = std::fs::File::options()
                .create(true)
                .append(true)
                .open(root.join("activations.txt"))
                .unwrap();
            writeln!(log, "{}", self.0 as usize).unwrap();
            return;
        }
        // SAFETY: These calls use the GPUI window's HWND on its owning UI thread.
        unsafe {
            if IsIconic(self.0) != 0 {
                ShowWindow(self.0, SW_RESTORE);
            }
            if GetForegroundWindow() != self.0 {
                SetForegroundWindow(self.0);
            }
        }
    }

    /// The flight to the main window outlasts the right to activate a window that the
    /// shortcut gave, but an app already in front may always do so.
    pub fn claim_foreground(&self) {
        if crate::UI_SMOKE.get().is_none() {
            // SAFETY: The UI thread activates its own GPUI window.
            unsafe { SetForegroundWindow(self.0) };
        }
    }

    // A system fade on either window would leave a second copy behind the move.
    fn disable_transitions(&self) {
        let disabled = 1i32;
        // SAFETY: The attribute takes a Win32 BOOL; disabled is a live 32-bit value.
        unsafe {
            DwmSetWindowAttribute(
                self.0,
                DWMWA_TRANSITIONS_FORCEDISABLED as u32,
                (&raw const disabled).cast(),
                size_of::<i32>() as u32,
            );
        }
    }

    /// Makes the window never take the focus, and ignore the pointer until `accept`.
    pub fn make_stage(&self) -> anyhow::Result<()> {
        self.disable_transitions();
        // Only a layered window passes the pointer on to other processes.
        let style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;
        // SAFETY: The style indices take integer flags; SWP_NOZORDER ignores the null HWND.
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

    /// Lets the pointer reach the window only inside `area`, in window pixels. A layered
    /// window either passes the pointer on everywhere or nowhere, so this must follow
    /// the pointer.
    pub fn accept(&self, area: Option<Bounds<DevicePixels>>) {
        let mut pointer = POINT::default();
        // SAFETY: plain Win32 calls with valid out pointers.
        unsafe {
            let inside = area.is_some_and(|area| {
                crate::UI_SMOKE.get().is_none()
                    && GetCursorPos(&mut pointer) != 0
                    && ScreenToClient(self.0, &mut pointer) != 0
                    && area.contains(&point(DevicePixels(pointer.x), DevicePixels(pointer.y)))
            });
            let old = GetWindowLongPtrW(self.0, GWL_EXSTYLE);
            let passes = WS_EX_TRANSPARENT as isize;
            let new = if inside { old & !passes } else { old | passes };
            if new != old {
                SetWindowLongPtrW(self.0, GWL_EXSTYLE, new);
            }
        }
    }

    fn client(&self) -> Option<RECT> {
        let mut client = RECT::default();
        let mut origin = POINT::default();
        // SAFETY: Both output buffers are writable and read only after both calls succeed.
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

    pub fn minimized(&self) -> bool {
        // SAFETY: Both queries take GPUI's opaque HWND by value.
        unsafe { IsWindowVisible(self.0) != 0 && IsIconic(self.0) != 0 }
    }

    pub async fn icon_bounds(
        &self,
        screen: &Screen,
        cx: &gpui_kit::AsyncApp,
    ) -> Option<Bounds<DevicePixels>> {
        if let Some(root) = crate::UI_SMOKE.get() {
            // Parked windows have no real button. Keep the entire flight offscreen.
            return root
                .join("taskbar-button")
                .exists()
                .then(|| area(parked_left() + 540, 1080, 48, 48));
        }
        // UI Automation can wait on Explorer. Never block the UI thread or delay a
        // shortcut indefinitely when the shell is unresponsive.
        let executor = cx.background_executor();
        let work = screen.work;
        let query = executor.spawn(async move { taskbar::button(work) });
        let timeout = executor.timer(std::time::Duration::from_millis(100));
        futures_lite::future::or(query, async {
            timeout.await;
            None
        })
        .await
    }

    /// Only an on-screen window can hand off its full content.
    pub fn prepare_handoff(&self) -> Option<Bounds<DevicePixels>> {
        // SAFETY: Both queries take GPUI's opaque HWND by value.
        if unsafe { IsIconic(self.0) != 0 || IsWindowVisible(self.0) == 0 } {
            return None;
        }
        let rect = self.client()?;
        self.disable_transitions();
        Some(area(
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
        ))
    }

    /// Where a minimized window that comes back maximized will be, and the scale there.
    pub fn restores_maximized(&self) -> Option<(Bounds<DevicePixels>, f32)> {
        let mut placement = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        // SAFETY: The queries take GPUI's opaque HWND by value and a writable buffer.
        let monitor = unsafe {
            if IsIconic(self.0) == 0
                || GetWindowPlacement(self.0, &mut placement) == 0
                || placement.flags & WPF_RESTORETOMAXIMIZED == 0
            {
                return None;
            }
            MonitorFromWindow(self.0, MONITOR_DEFAULTTONEAREST)
        };
        let screen = screen(monitor).ok()?;
        Some((screen.work, screen.scale))
    }

    /// Shows the window at `at` without focusing it.
    pub fn show(&self, at: Bounds<DevicePixels>) {
        self.place(at);
        // SAFETY: The UI thread shows its own GPUI window with a valid show command.
        unsafe { ShowWindow(self.0, SW_SHOWNA) };
    }

    fn place(&self, at: Bounds<DevicePixels>) {
        // Arriving on a screen with another DPI resizes the window and its frame.
        for _ in 0..2 {
            let mut outer = RECT::default();
            let Some(client) = self.client() else { return };
            // SAFETY: outer is writable; SWP_NOZORDER makes the insert-after HWND unused.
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
        // SAFETY: GWL_EXSTYLE reads and writes flags, not a pointer or window procedure.
        unsafe {
            let old = GetWindowLongPtrW(self.0, GWL_EXSTYLE);
            let style = old & !(WS_EX_APPWINDOW as isize) | WS_EX_NOACTIVATE as isize;
            SetWindowLongPtrW(self.0, GWL_EXSTYLE, style);
        };
        self.show(area(parked_left(), 0, size.width.0, size.height.0));
    }

    pub fn hide(&self) {
        // SAFETY: The UI thread hides its own GPUI window with a valid show command.
        unsafe { ShowWindow(self.0, SW_HIDE) };
    }
}

/// Whether all of `modifiers` are down.
pub fn holds(modifiers: Modifiers) -> bool {
    if let Some(root) = crate::UI_SMOKE.get() {
        return !root.join("modifier-up").exists();
    }
    // SAFETY: plain Win32 call. The high bit is set while the key is down.
    let down = |key| unsafe { GetAsyncKeyState(i32::from(key)) } < 0;
    [
        (Modifiers::CONTROL, down(VK_CONTROL)),
        (Modifiers::ALT, down(VK_MENU)),
        (Modifiers::SHIFT, down(VK_SHIFT)),
        (Modifiers::META, down(VK_LWIN) || down(VK_RWIN)),
    ]
    .iter()
    .all(|&(modifier, down)| down || !modifiers.contains(modifier))
}

/// Runs the timers that are due. Windows delivers them only once no other message waits,
/// which a busy window can put off for seconds, and `global_hotkey` notices the main key
/// going up in one.
pub fn run_due_timers() {
    let mut message = MSG::default();
    // SAFETY: plain Win32 calls with a valid out pointer, on this thread's own queue.
    unsafe {
        while PeekMessageW(
            &mut message,
            std::ptr::null_mut(),
            WM_TIMER,
            WM_TIMER,
            PM_REMOVE,
        ) != 0
        {
            DispatchMessageW(&message);
        }
    }
}

fn parked_left() -> i32 {
    // SAFETY: SM_XVIRTUALSCREEN is a valid metric index; no pointers are required.
    unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) - 8000 }
}

/// Windows scales the logical pixels of a window by the display that it opens on.
pub fn home(
    display: Option<DisplayId>,
    mut bounds: Bounds<Pixels>,
    scale: f32,
) -> (Bounds<Pixels>, f32) {
    if crate::UI_SMOKE.get().is_some() {
        bounds.origin = point(px(parked_left() as f32 / scale), px(0.));
        return (bounds, scale);
    }
    let monitor = display.map_or_else(
        // SAFETY: plain Win32 call that takes the point by value.
        || unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) },
        |display| u64::from(display) as HMONITOR,
    );
    (bounds, screen(monitor).map_or(scale, |screen| screen.scale))
}

impl Screen {
    /// The screen under the pointer.
    pub fn at_pointer(scale: f32) -> anyhow::Result<Self> {
        if crate::UI_SMOKE.get().is_some() {
            return Ok(Self {
                work: area(parked_left(), 0, 1920, 1080),
                scale,
            });
        }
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

#[cfg(test)]
mod tests {
    use std::{cell::Cell, ptr::null_mut, time::Duration};
    use windows_sys::Win32::{
        Foundation::HWND,
        System::Threading::GetCurrentThreadId,
        UI::WindowsAndMessaging::{KillTimer, PostThreadMessageW, SetTimer, WM_APP},
    };

    thread_local!(static RAN: Cell<bool> = const { Cell::new(false) });

    unsafe extern "system" fn ran(_: HWND, _: u32, _: usize, _: u32) {
        RAN.set(true);
    }

    #[test]
    fn a_due_timer_runs_while_other_messages_wait() {
        // SAFETY: plain Win32 calls on this thread's own message queue.
        unsafe {
            let timer = SetTimer(null_mut(), 0, 10, Some(ran));
            assert_ne!(timer, 0);
            assert_ne!(PostThreadMessageW(GetCurrentThreadId(), WM_APP, 0, 0), 0);
            std::thread::sleep(Duration::from_millis(50));
            super::run_due_timers();
            KillTimer(null_mut(), timer);
        }
        assert!(RAN.get());
    }
}
