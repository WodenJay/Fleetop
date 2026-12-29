use std::{env, io, process::Stdio, thread};
use tray_icon::{
    MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem},
};

use super::{
    Client, Connection,
    live::{Live, Viewer},
};
use std::sync::{Arc, OnceLock, Weak};

static MONITOR: OnceLock<Weak<Live>> = OnceLock::new();

pub(super) fn register_monitor(live: &Arc<Live>) {
    let _ = MONITOR.set(Arc::downgrade(live));
}

pub(super) fn opening() -> Option<Viewer> {
    Some(MONITOR.get()?.upgrade()?.viewing())
}

fn create() -> Result<TrayIcon, Box<dyn std::error::Error>> {
    let image = image::load_from_memory(crate::ICON_72_PNG)?.into_rgba8();
    let (width, height) = image.dimensions();
    let menu = Menu::new();
    let open = MenuItem::new("Show Fleetop", true, None);
    menu.append(&open)?;
    menu.append(&MenuItem::new("Exit", true, None))?;
    let open_id = open.id().clone();
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
        if event.id == open_id {
            activate();
        } else {
            thread::spawn(|| {
                if let Err(error) = Client::stop() {
                    super::alerts::notify(error.to_string());
                }
            });
        }
    })));
    TrayIconEvent::set_event_handler(Some(|event| {
        if matches!(
            event,
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
        ) {
            activate();
        }
    }));
    Ok(TrayIconBuilder::new()
        .with_icon(tray_icon::Icon::from_rgba(image.into_raw(), width, height)?)
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip("Fleetop")
        .build()?)
}

fn activate() {
    if let Err(error) = show() {
        super::alerts::notify(error.to_string());
    }
}

// A cold GUI can reach its first subscription after this process has exited.
static GENERATION: std::sync::OnceLock<u128> = std::sync::OnceLock::new();

pub(super) fn run(
    generation: u128,
    monitor: impl FnOnce() -> io::Result<Connection> + Send + 'static,
) -> io::Result<Connection> {
    GENERATION.set(generation).unwrap();
    if super::home().is_some() {
        super::shortcut::worker();
        return monitor();
    }
    #[cfg(target_os = "linux")]
    {
        super::shortcut::worker();
        // ksni owns its D-Bus thread and needs neither GTK nor a display connection.
        let _icon = env::var_os("DBUS_SESSION_BUS_ADDRESS").and_then(|_| create().ok());
        monitor()
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::{
            System::Threading::GetCurrentThreadId, UI::WindowsAndMessaging::*,
        };
        let _icon = create().ok();
        // Even if the tray fails, establish the message queue for shortcut registration.
        let mut message = MSG::default();
        // SAFETY: message is writable and a null HWND selects this thread's queue.
        unsafe {
            PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
        }
        // SAFETY: GetCurrentThreadId takes no arguments and has no preconditions.
        let owner = unsafe { GetCurrentThreadId() };
        let mut shortcuts = super::shortcut::windows(owner);
        // Keep monitoring independent of the native menu's modal loop.
        let worker = thread::spawn(move || {
            let result = monitor();
            // SAFETY: the tray owner stays alive until this worker returns.
            unsafe { PostThreadMessageW(owner, WM_QUIT, 0, 0) };
            result
        });
        // SAFETY: GetMessage initializes the MSG passed to the dispatcher.
        unsafe {
            while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
                if message.message == WM_APP && message.hwnd.is_null() {
                    shortcuts(&message);
                    continue;
                }
                if message.message == WM_HOTKEY {
                    shortcuts(&message);
                }
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        worker.join().expect("resident monitoring failed")
    }
    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
        if !desktop_available() {
            return monitor();
        }
        let app = NSApplication::sharedApplication(objc2::MainThreadMarker::new().unwrap());
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        let _icon = create().ok();
        super::shortcut::macos();
        // AppKit must own the main thread. Keep the shutdown pipe open until exit.
        thread::spawn(move || {
            let result = monitor();
            std::process::exit(if result.is_ok() { 0 } else { 1 });
        });
        app.run();
        Err(io::Error::other("Desktop session ended"))
    }
}

pub(super) fn desktop_available() -> bool {
    #[cfg(target_os = "linux")]
    return ["DISPLAY", "WAYLAND_DISPLAY"]
        .iter()
        .any(|key| env::var_os(key).is_some_and(|v| !v.is_empty()));
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::StationsAndDesktops::*;
        let mut flags = USEROBJECTFLAGS::default();
        // SAFETY: borrowed process station, writable buffer sized for UOI_FLAGS.
        unsafe {
            GetUserObjectInformationW(
                GetProcessWindowStation(),
                UOI_FLAGS,
                (&raw mut flags).cast(),
                std::mem::size_of_val(&flags) as u32,
                std::ptr::null_mut(),
            ) != 0
                && flags.dwFlags & windows_sys::Win32::UI::WindowsAndMessaging::WSF_VISIBLE as u32
                    != 0
        }
    }
    #[cfg(target_os = "macos")]
    {
        #[link(name = "CoreGraphics", kind = "framework")]
        unsafe extern "C" {
            fn CGSessionCopyCurrentDictionary() -> *const std::ffi::c_void;
            fn CFRelease(value: *const std::ffi::c_void);
        }
        // SAFETY: a null result means there is no window server session. Release the owned copy.
        unsafe {
            let session = CGSessionCopyCurrentDictionary();
            if session.is_null() {
                return false;
            }
            CFRelease(session);
            true
        }
    }
}

pub fn show() -> io::Result<()> {
    launch(false, opening())
}

pub(super) fn launch(shortcut: bool, opening: Option<Viewer>) -> io::Result<()> {
    let exe = super::gui_executable()?;
    if !exe.is_file() {
        return Err(super::missing_desktop());
    }
    #[cfg(unix)]
    let mut command = super::launch_command(exe)?;
    #[cfg(windows)]
    let mut command = {
        use std::os::windows::process::CommandExt;
        let mut command = std::process::Command::new(exe);
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        command
    };
    if let Some(home) = super::home() {
        if env::var_os("FLEETOP_TEST_GUI").is_some() {
            let result = command
                .current_dir(home)
                .args(["--ui-smoke", "--package"])
                .status()?;
            return if result.success() {
                Ok(())
            } else {
                Err(io::Error::other(result.to_string()))
            };
        }
        if !cfg!(debug_assertions) || env::var_os("FLEETOP_UI_SMOKE").is_none() {
            return Err(io::Error::other(
                "Fleetop desktop is not installed in this isolated environment.",
            ));
        }
        command.current_dir(home).args(["--ui-smoke", "--tray"]);
    }
    if shortcut {
        command.arg("--shortcut");
    }
    // The standalone CLI also opens the GUI without running a tray.
    let generation = match GENERATION.get() {
        Some(&generation) => generation,
        None => super::stop_token(None)?,
    };
    let mut child = command
        .env(super::LAUNCH_GENERATION, generation.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    thread::spawn(move || {
        // Cover startup, including a cold Peek cancelled before subscription.
        let _opening = opening;
        let _ = child.wait();
    });
    Ok(())
}
