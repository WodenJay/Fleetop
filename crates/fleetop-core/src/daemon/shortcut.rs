//! The resident owns one binding. Only a ready GUI receives key transitions;
//! while it starts, a release cancels the pending Peek instead of replaying it.
use super::{Client, Connection, Request, receive, send, tray};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use serde::{Deserialize, Serialize};
use std::{
    io,
    sync::{OnceLock, mpsc},
    thread,
};

pub const DEFAULT: &str = "Alt+F";

pub fn parse(text: &str) -> Result<HotKey, &'static str> {
    let tokens: Vec<_> = text
        .split('+')
        .map(|token| match token.trim() {
            win if win.eq_ignore_ascii_case("win") => "Super",
            token => token,
        })
        .collect();
    let hotkey: HotKey = tokens.join("+").parse().map_err(|_| "Unsupported key")?;
    if hotkey.mods.is_empty() {
        return Err("Add Ctrl, Alt, Shift or Win");
    }
    Ok(hotkey)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shortcut {
    Toggle,
    Peek,
    Release,
    Interrupt,
}

impl Client {
    pub fn shortcuts(mut self, mut handle: impl FnMut(Shortcut)) -> io::Result<()> {
        send(&mut self.conn, Request::Shortcuts)?;
        loop {
            handle(receive(&mut self.conn)?);
        }
    }

    /// A recording lasts at most as long as the requesting connection.
    pub fn record_shortcut(&mut self, recording: bool) -> io::Result<Option<String>> {
        send(&mut self.conn, Request::RecordShortcut(recording))?;
        receive(&mut self.conn)
    }

    #[cfg(debug_assertions)]
    pub fn simulate_shortcut(&mut self, pressed: bool) -> io::Result<()> {
        send(&mut self.conn, Request::SimulateShortcut(pressed))?;
        receive(&mut self.conn)
    }
}

type Work = Box<dyn FnOnce(&mut Owner) + Send>;
static DISPATCH: OnceLock<Box<dyn Fn(Work) + Send + Sync>> = OnceLock::new();

fn dispatch(work: impl FnOnce(&mut Owner) + Send + 'static) {
    if let Some(dispatch) = DISPATCH.get() {
        dispatch(Box::new(work));
    }
}

pub(super) fn configure(fields: &serde_json::Map<String, serde_json::Value>) {
    let binding = match fields.get("window_hotkey") {
        None => Some(DEFAULT.to_owned()),
        Some(value) => value.as_str().map(str::to_owned),
    };
    let hold = fields.get("shortcut_mode").is_some_and(|v| v == "hold");
    dispatch(move |owner| {
        owner.binding = binding;
        owner.hold = hold;
        owner.register();
    });
}

pub(super) fn subscribe(conn: Connection) {
    dispatch(move |owner| {
        // A terminal-only resident may have started before the first desktop launch.
        if owner.active.is_none() {
            owner.register();
        }
        owner.gui = Some(conn);
        if let Some(event) = owner.pending.take() {
            owner.deliver(event);
        }
    });
}

pub(super) fn recording(change: Option<bool>) -> Option<String> {
    let (tx, rx) = mpsc::channel();
    dispatch(move |owner| {
        if let Some(start) = change {
            if start {
                owner.recorders += 1;
            } else {
                owner.recorders -= 1;
            }
            owner.register();
        }
        let _ = tx.send(owner.error.clone());
    });
    rx.recv_timeout(std::time::Duration::from_secs(2))
        .unwrap_or_else(|_| Some("Global shortcuts are unavailable in this session.".into()))
}

#[cfg(debug_assertions)]
pub(super) fn simulate(pressed: bool) {
    if super::home().is_some() && std::env::var_os("FLEETOP_UI_SMOKE").is_some() {
        dispatch(move |owner| owner.input(pressed));
    }
}

#[derive(Default)]
pub(super) struct Owner {
    manager: Option<GlobalHotKeyManager>,
    binding: Option<String>,
    active: Option<HotKey>,
    error: Option<String>,
    hold: bool,
    recorders: usize,
    gui: Option<Connection>,
    pending: Option<Shortcut>,
}

impl Owner {
    fn register(&mut self) {
        let wanted = self.binding.as_deref().filter(|_| self.recorders == 0);
        let key = wanted.map(parse).transpose();
        if key == Ok(self.active) {
            self.error = None;
            return;
        }
        if let Some(old) = self.active.take() {
            if let Some(manager) = &self.manager {
                let _ = manager.unregister(old);
            }
            self.deliver(Shortcut::Interrupt);
            self.pending = None;
        }
        self.error = None;
        let Some(text) = &self.binding else { return };
        let key = match key {
            Ok(Some(key)) => key,
            Ok(None) => return,
            Err(error) => {
                self.error = Some(error.into());
                return;
            }
        };
        if super::home().is_none() {
            if cfg!(target_os = "linux")
                && (std::env::var_os("WAYLAND_DISPLAY").is_some()
                    || std::env::var("XDG_SESSION_TYPE")
                        .is_ok_and(|v| v.eq_ignore_ascii_case("wayland")))
            {
                self.error = Some(
                    "Global shortcuts are unavailable on Wayland. Use the tray to open Fleetop."
                        .into(),
                );
                return;
            }
            if !super::gui_executable().is_ok_and(|exe| exe.is_file()) {
                self.error = Some("Install Fleetop desktop to enable global shortcuts.".into());
                return;
            }
            #[cfg(target_os = "linux")]
            if std::env::var_os("DISPLAY").is_none() {
                self.error = Some(
                    "Global shortcuts are unavailable. Restart Fleetop from your desktop.".into(),
                );
                return;
            }
            if self.manager.is_none() {
                self.manager = GlobalHotKeyManager::new().ok();
            }
            let Some(manager) = &self.manager else {
                self.error =
                    Some("Global shortcuts are unavailable. Use the tray to open Fleetop.".into());
                return;
            };
            if let Err(error) = manager.register(key) {
                self.error = Some(match error {
                    global_hotkey::Error::AlreadyRegistered(_) => {
                        format!("{text} is already used by another app")
                    }
                    _ => format!("Could not enable {text}. Try another shortcut."),
                });
                return;
            }
        }
        self.active = Some(key);
    }

    fn deliver(&mut self, event: Shortcut) -> bool {
        if let Some(gui) = &mut self.gui
            && send(gui, event).is_ok()
        {
            return true;
        }
        self.gui = None;
        false
    }

    fn input(&mut self, pressed: bool) {
        if self.active.is_none() {
            return;
        }
        let event = match (self.hold, pressed) {
            (false, false) => return,
            (false, true) => Shortcut::Toggle,
            (true, true) => Shortcut::Peek,
            (true, false) => Shortcut::Release,
        };
        #[cfg(windows)]
        if pressed && super::home().is_none() {
            use windows_sys::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
            // SAFETY: ASFW_ANY is valid even when the GUI has not started yet.
            unsafe {
                AllowSetForegroundWindow(ASFW_ANY);
            }
        }
        let opening = if pressed { tray::opening() } else { None };
        if self.deliver(event) {
            return;
        }
        if !pressed {
            self.pending = None;
            return;
        }
        self.pending = Some(event);
        if let Err(error) = tray::launch(true, opening) {
            self.pending = None;
            super::alerts::notify(error.to_string());
        }
    }
}

fn install(dispatcher: impl Fn(Work) + Send + Sync + 'static) {
    let _ = DISPATCH.set(Box::new(dispatcher));
    if super::home().is_none() {
        GlobalHotKeyEvent::set_event_handler(Some(|event: GlobalHotKeyEvent| {
            dispatch(move |owner| {
                if owner.active.is_some_and(|key| key.id() == event.id) {
                    owner.input(event.state == HotKeyState::Pressed);
                }
            });
        }));
    }
}

pub(super) fn worker() {
    let (tx, rx) = mpsc::channel::<Work>();
    install(move |work| {
        let _ = tx.send(work);
    });
    thread::spawn(move || {
        let mut owner = Owner::default();
        for work in rx {
            work(&mut owner);
        }
    });
}

#[cfg(windows)]
pub(super) fn windows(thread: u32) -> impl FnMut() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_APP};
    let (tx, rx) = mpsc::channel::<Work>();
    install(move |work| {
        if tx.send(work).is_ok() {
            // SAFETY: WM_APP only wakes the tray thread; the channel owns the work.
            unsafe {
                PostThreadMessageW(thread, WM_APP, 0, 0);
            }
        }
    });
    let mut owner = Owner::default();
    move || {
        for work in rx.try_iter() {
            work(&mut owner);
        }
    }
}

#[cfg(target_os = "macos")]
pub(super) fn macos() {
    thread_local!(static OWNER: std::cell::RefCell<Owner> = Default::default());
    install(|work| {
        dispatch2::DispatchQueue::main().exec_async(move || {
            OWNER.with_borrow_mut(work);
        })
    });
}
