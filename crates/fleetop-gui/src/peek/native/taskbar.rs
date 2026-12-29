//! Find the running window's button, not the daemon's notification icon.
use super::area;
use gpui_kit::{Bounds, DevicePixels};
use windows::{
    Win32::{
        Foundation::HWND,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
        UI::Accessibility::{
            CUIAutomation, IUIAutomation, TreeScope_Descendants, UIA_ButtonControlTypeId,
            UIA_ControlTypePropertyId, UIA_NamePropertyId,
        },
    },
    core::w,
};
use windows_sys::Win32::{
    Foundation::POINT,
    Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint, MonitorFromWindow},
    UI::WindowsAndMessaging::FindWindowExW,
};

pub fn button(work: Bounds<DevicePixels>) -> Option<Bounds<DevicePixels>> {
    // SAFETY: This worker owns all COM references until find returns, and balances
    // both S_OK and S_FALSE before returning the worker to the pool.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
        let found = find(work).ok().flatten();
        CoUninitialize();
        found
    }
}

fn find(work: Bounds<DevicePixels>) -> windows::core::Result<Option<Bounds<DevicePixels>>> {
    // SAFETY: COM is initialized on this thread. Only query Explorer's taskbars;
    // UI Automation returns an error if a handle or element is no longer valid.
    unsafe {
        let ui: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let buttons = ui.CreatePropertyCondition(
            UIA_ControlTypePropertyId,
            &UIA_ButtonControlTypeId.0.into(),
        )?;
        let cache = ui.CreateCacheRequest()?;
        cache.AddProperty(UIA_NamePropertyId)?;
        let target = MonitorFromPoint(
            POINT {
                x: work.left().0,
                y: work.top().0,
            },
            MONITOR_DEFAULTTONEAREST,
        );
        let mut other_screen = None;
        for class in [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")] {
            let mut bar = std::ptr::null_mut();
            loop {
                bar = FindWindowExW(std::ptr::null_mut(), bar, class.as_ptr(), std::ptr::null());
                if bar.is_null() {
                    break;
                }
                let root = ui.ElementFromHandle(HWND(bar))?;
                let items = root.FindAllBuildCache(TreeScope_Descendants, &buttons, &cache)?;
                for i in 0..items.Length()? {
                    let item = items.GetElement(i)?;
                    if !is_fleetop(&item.CachedName()?.to_string())
                        || item.CurrentIsOffscreen()?.as_bool()
                    {
                        continue;
                    }
                    let class = item.CurrentClassName()?.to_string();
                    if !matches!(
                        class.as_str(),
                        "Taskbar.TaskListButtonAutomationPeer" | "MSTaskListWClass"
                    ) {
                        continue;
                    }
                    let r = item.CurrentBoundingRectangle()?;
                    // With labels enabled the centre belongs to the text, not the icon.
                    let width = r.right - r.left;
                    let height = r.bottom - r.top;
                    if width > 0 && height > 0 && width <= height * 3 / 2 {
                        let rect = area(r.left, r.top, width, height);
                        if MonitorFromWindow(bar, MONITOR_DEFAULTTONEAREST) == target {
                            return Ok(Some(rect));
                        }
                        other_screen = Some(rect);
                        break;
                    }
                }
            }
        }
        Ok(other_screen)
    }
}

fn is_fleetop(name: &str) -> bool {
    let app = match name.split_once(" - ") {
        Some((app, count)) if count.starts_with(char::is_numeric) => app,
        _ => name,
    };
    app.eq_ignore_ascii_case("Fleetop") || app.eq_ignore_ascii_case("fleetop-gui")
}

#[cfg(test)]
mod tests {
    #[test]
    fn identifies_the_application_before_the_localized_window_count() {
        for name in [
            "Fleetop",
            "fleetop-gui - 1 个运行窗口",
            "Fleetop - 1 running window",
        ] {
            assert!(super::is_fleetop(name));
        }
        assert!(!super::is_fleetop("Fleetop - Code"));
        assert!(!super::is_fleetop("NotFleetop - 1 running window"));
        assert!(!super::is_fleetop("Fleetop Docs - 1 running window"));
    }
}
