//! The media keys of a keyboard, for the slideshow (spec UX-02): play stops and
//! goes on, next and previous turn the pictures. GPUI passes them on as no key
//! at all, so they are read from the system's events: here on macOS, and with
//! the messages of the pen on Windows.

use super::command::Cmd;
use std::sync::atomic::{AtomicU8, Ordering};

static PRESSED: AtomicU8 = AtomicU8::new(0);

/// The numbers macOS gives the keys in its system events.
const PLAY: u8 = 16;
const NEXT: u8 = 17;
const PREVIOUS: u8 = 18;
const FAST: u8 = 19;
const REWIND: u8 = 20;

/// What the media key pressed since the last call asks for.
pub fn take() -> Option<Cmd> {
    match PRESSED.swap(0, Ordering::Relaxed) {
        PLAY => Some(Cmd::Slideshow),
        NEXT | FAST => Some(Cmd::Next),
        PREVIOUS | REWIND => Some(Cmd::Previous),
        _ => None,
    }
}

/// Read a system event's number: the key in its upper half, and below it
/// whether the key went down.
#[cfg(any(target_os = "macos", test))]
fn note(data: isize) {
    let key = (data >> 16 & 0xFF) as u8;
    let goes_down = data >> 8 & 0xFF == 0x0A;
    if goes_down {
        PRESSED.store(key, Ordering::Relaxed);
    }
}

/// Start listening; call it once the event loop runs.
#[cfg(target_os = "macos")]
pub fn watch() {
    use block2::RcBlock;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};

    const SYSTEM_DEFINED: u64 = 14;
    const MEDIA_KEYS: i16 = 8;
    let handler = RcBlock::new(|event: *mut AnyObject| -> *mut AnyObject {
        // SAFETY: the system calls the monitor on the main thread with a live
        // event of the one kind asked for.
        unsafe {
            let subtype: i16 = msg_send![event, subtype];
            if subtype == MEDIA_KEYS {
                note(msg_send![event, data1]);
            }
        }
        event
    });
    // SAFETY: the class method takes a mask and a block of this shape. The
    // application keeps the monitor for as long as it runs.
    let _: *mut AnyObject = unsafe {
        msg_send![
            class!(NSEvent),
            addLocalMonitorForEventsMatchingMask: 1u64 << SYSTEM_DEFINED,
            handler: &*handler
        ]
    };
}

#[cfg(not(target_os = "macos"))]
pub fn watch() {}

/// A key pressed on Windows, by its virtual number.
#[cfg(any(windows, test))]
pub fn note_key(number: u16) {
    let key = match number {
        0xB0 => NEXT,
        0xB1 => PREVIOUS,
        0xB3 => PLAY,
        _ => return,
    };
    PRESSED.store(key, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_media_key_counts_once_when_it_goes_down() {
        let event = |key: u8, state: isize| note(isize::from(key) << 16 | state << 8);
        event(NEXT, 0x0B);
        assert_eq!(take(), None, "that was the key coming up");
        event(NEXT, 0x0A);
        assert_eq!(take(), Some(Cmd::Next));
        assert_eq!(take(), None);
        event(PLAY, 0x0A);
        assert_eq!(take(), Some(Cmd::Slideshow));
        note_key(0xB0);
        assert_eq!(take(), Some(Cmd::Next), "the same key on Windows");
        note_key(0x41);
        assert_eq!(take(), None);
        event(REWIND, 0x0A);
        assert_eq!(take(), Some(Cmd::Previous));
    }
}
