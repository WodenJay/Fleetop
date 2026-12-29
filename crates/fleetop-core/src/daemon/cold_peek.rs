//! Before the GUI subscribes there is no window watching the shortcut modifiers.
//! A lapse rules out Keep peek, but is only reported when the main key goes up.
use super::shortcut::Shortcut;
use async_channel::{Receiver, Sender};
#[cfg(unix)]
use global_hotkey::hotkey::Modifiers;
use std::{thread, time::Duration};

#[cfg(unix)]
pub(super) fn watch(modifiers: Modifiers) -> Receiver<()> {
    let (send, watch) = async_channel::bounded(1);
    thread::spawn(move || {
        #[cfg(target_os = "macos")]
        observe(send, || holds(modifiers));
        #[cfg(target_os = "linux")]
        {
            use x11rb::{connection::Connection, protocol::xproto::ConnectionExt};
            let Ok((connection, screen)) = x11rb::connect(None) else {
                return;
            };
            let root = connection.setup().roots[screen].root;
            observe(send, || {
                connection
                    .query_pointer(root)
                    .ok()
                    .and_then(|query| query.reply().ok())
                    .is_some_and(|reply| holds(modifiers, reply.mask))
            });
        }
    });
    watch
}

fn observe(send: Sender<()>, held: impl Fn() -> bool) {
    // Either end can stop the watch: the main key went up or the modifiers lapsed.
    while !send.is_closed() && held() {
        thread::sleep(Duration::from_millis(10));
    }
}

pub(super) fn release(watch: Receiver<()>) -> Shortcut {
    if watch.is_closed() {
        Shortcut::Interrupt
    } else {
        Shortcut::Release
    }
}

#[cfg(target_os = "macos")]
/// Whether all of `modifiers` are down.
pub fn holds(modifiers: Modifiers) -> bool {
    use objc2_app_kit::{NSEvent, NSEventModifierFlags};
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

#[cfg(target_os = "linux")]
pub fn holds(modifiers: Modifiers, down: x11rb::protocol::xproto::KeyButMask) -> bool {
    use x11rb::protocol::xproto::KeyButMask;
    [
        (Modifiers::CONTROL, KeyButMask::CONTROL),
        (Modifiers::ALT, KeyButMask::MOD1),
        (Modifiers::SHIFT, KeyButMask::SHIFT),
        (Modifiers::META, KeyButMask::MOD4),
    ]
    .iter()
    .all(|&(modifier, mask)| down.contains(mask) || !modifiers.contains(modifier))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_requires_a_live_modifier_watch() {
        let (send, watch) = async_channel::bounded(1);
        assert_eq!(release(watch.clone()), Shortcut::Release);
        drop(send);
        assert_eq!(release(watch), Shortcut::Interrupt);
    }

    #[test]
    fn losing_a_modifier_during_startup_disables_keep_but_waits_for_the_main_key() {
        let (send, watch) = async_channel::bounded(1);
        observe(send, || false);
        assert_eq!(release(watch), Shortcut::Interrupt);
    }
}
