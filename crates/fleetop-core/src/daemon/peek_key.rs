//! RegisterHotKey matches the chord, not the bare key left repeating after Alt goes up.
//! Limit the filter to one already-triggered Peek, on the tray's message thread.
use super::shortcut::{self, Shortcut};
use std::{cell::Cell, io, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{LPARAM, LRESULT, WPARAM},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

thread_local! {
    static HELD: Cell<Hold> = Cell::default();
}

pub(super) struct PeekKey(HHOOK);

impl PeekKey {
    pub fn capture(chord: LPARAM) -> io::Result<Option<Self>> {
        let key = (chord as u32 >> 16) as u16;
        let modifiers = chord as u32 & 0xffff;
        // A quick tap may be over before WM_HOTKEY gets dispatched.
        if !down(key) {
            return Ok(None);
        }
        // SAFETY: low-level callbacks run on this message thread, in this process.
        let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(filter), null_mut(), 0) };
        if hook.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut hold = Hold::new(key, modifiers);
        hold.check_modifiers(down);
        HELD.set(hold);
        Ok(Some(Self(hook)))
    }
}

fn down(key: u16) -> bool {
    // SAFETY: GetAsyncKeyState accepts virtual key codes.
    unsafe { GetAsyncKeyState(i32::from(key)) < 0 }
}

impl Drop for PeekKey {
    fn drop(&mut self) {
        HELD.set(Hold::default());
        // SAFETY: this guard owns the hook for the duration of the hold.
        unsafe { UnhookWindowsHookEx(self.0) };
    }
}

unsafe extern "system" fn filter(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION Windows provides this structure until the callback returns.
        let event = unsafe { &*(data as *const KBDLLHOOKSTRUCT) };
        let mut held = HELD.get();
        let input = held.input(event.vkCode as u16, event.flags & LLKHF_UP != 0, down);
        HELD.set(held);
        match input {
            Input::Repeat => return 1,
            Input::Release(reason) => shortcut::key_up(reason),
            Input::Pass => {}
        }
    }
    // SAFETY: forward the original arguments; Windows ignores the hook handle.
    unsafe { CallNextHookEx(null_mut(), code, message, data) }
}

#[derive(Debug, PartialEq, Eq)]
enum Input {
    Pass,
    Repeat,
    Release(Shortcut),
}

#[derive(Clone, Copy, Default)]
struct Hold {
    key: u16,
    modifiers: u32,
    release: Option<Shortcut>,
}

impl Hold {
    fn new(key: u16, modifiers: u32) -> Self {
        Self {
            key,
            modifiers,
            release: Some(Shortcut::Release),
        }
    }

    fn check_modifiers(&mut self, down: impl Fn(u16) -> bool) {
        for (modifier, left, right) in [
            (MOD_ALT, VK_LMENU, VK_RMENU),
            (MOD_CONTROL, VK_LCONTROL, VK_RCONTROL),
            (MOD_SHIFT, VK_LSHIFT, VK_RSHIFT),
            (MOD_WIN, VK_LWIN, VK_RWIN),
        ] {
            if self.modifiers & modifier != 0 && !down(left) && !down(right) {
                self.release = Some(Shortcut::Interrupt);
            }
        }
    }

    fn input(&mut self, key: u16, up: bool, down: impl Fn(u16) -> bool) -> Input {
        let Some(reason) = self.release else {
            return Input::Pass;
        };
        if key == self.key {
            if !up {
                return Input::Repeat;
            }
            self.release = None;
            return Input::Release(reason);
        }
        if up {
            // Windows calls the hook before it updates the asynchronous key state.
            self.check_modifiers(|other| other != key && down(other));
        }
        Input::Pass
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_peek_key_repeats_are_blocked_until_key_up() {
        let mut hold = Hold::new(VK_F, MOD_ALT);
        let mut input = |key, up| hold.input(key, up, |k| k == VK_LMENU || k == VK_F);
        assert_eq!(input(VK_LMENU, true), Input::Pass);
        assert_eq!(input(VK_F, false), Input::Repeat);
        assert_eq!(input(VK_G, false), Input::Pass);
        assert_eq!(input(VK_F, false), Input::Repeat);
        assert_eq!(input(VK_LMENU, false), Input::Pass);
        assert_eq!(input(VK_F, true), Input::Release(Shortcut::Interrupt));
        assert_eq!(input(VK_F, false), Input::Pass);
    }

    #[test]
    fn keep_needs_the_logical_modifier_from_capture_to_release() {
        let mut late = Hold::new(VK_F, MOD_ALT);
        late.check_modifiers(|_| false);
        assert_eq!(
            late.input(VK_F, true, |_| true),
            Input::Release(Shortcut::Interrupt)
        );

        let mut both = Hold::new(VK_F, MOD_SHIFT);
        both.input(VK_LSHIFT, true, |key| key == VK_RSHIFT);
        assert_eq!(
            both.input(VK_F, true, |_| true),
            Input::Release(Shortcut::Release)
        );
    }

    #[test]
    fn a_quick_main_key_release_is_reported_without_waiting_for_a_timer() {
        let mut hold = Hold::new(VK_F, MOD_ALT);
        let mut input = |key| hold.input(key, true, |k| k == VK_LMENU);
        assert_eq!(input(VK_LSHIFT), Input::Pass);
        assert_eq!(input(VK_F), Input::Release(Shortcut::Release));
        assert_eq!(input(VK_F), Input::Pass);
    }
}
