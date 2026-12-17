//! What a pen on a tablet says besides its place: how hard it presses, how far
//! it leans and which end is down (spec PT-01). GPUI passes on only the place,
//! so the rest is read from the system's events before GPUI gets them. Without a pen the answers are those of a mouse.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// Thousandths; a mouse presses fully.
static PRESSURE: AtomicU32 = AtomicU32::new(1000);
static LEAN: AtomicU32 = AtomicU32::new(0);
static ERASER: AtomicBool = AtomicBool::new(false);

/// From 0 to 1.
pub fn pressure() -> f32 {
    PRESSURE.load(Ordering::Relaxed) as f32 / 1000.
}

/// From 0, upright, to 1, flat on the tablet.
pub fn lean() -> f32 {
    LEAN.load(Ordering::Relaxed) as f32 / 1000.
}

pub fn is_eraser() -> bool {
    ERASER.load(Ordering::Relaxed)
}

fn note(pressure: f32, lean: f32) {
    let thousandths = |value: f32| (value.clamp(0., 1.) * 1000.).round() as u32;
    PRESSURE.store(thousandths(pressure), Ordering::Relaxed);
    LEAN.store(thousandths(lean), Ordering::Relaxed);
}

/// Start listening; call it once the event loop runs.
#[cfg(target_os = "macos")]
pub fn watch() {
    use block2::RcBlock;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSPoint;

    // NSEventType values, and the subtypes of a mouse event a tablet sent.
    const LEFT_DOWN: usize = 1;
    const LEFT_DRAGGED: usize = 6;
    const TABLET_PROXIMITY: usize = 24;
    const FROM_TABLET: i16 = 1;
    const ERASER_END: usize = 2;

    let handler = RcBlock::new(|event: *mut AnyObject| -> *mut AnyObject {
        // SAFETY: the system calls the monitor on the main thread with a live
        // event, and every property is read only for the types that have it.
        unsafe {
            let kind: usize = msg_send![event, type];
            if kind == TABLET_PROXIMITY {
                let enters: bool = msg_send![event, isEnteringProximity];
                let device: usize = msg_send![event, pointingDeviceType];
                ERASER.store(enters && device == ERASER_END, Ordering::Relaxed);
                if !enters {
                    note(1., 0.);
                }
            } else {
                let subtype: i16 = msg_send![event, subtype];
                if subtype == FROM_TABLET {
                    let pressure: f32 = msg_send![event, pressure];
                    let tilt: NSPoint = msg_send![event, tilt];
                    note(pressure, tilt.x.hypot(tilt.y) as f32);
                } else {
                    note(1., 0.);
                }
            }
        }
        event
    });
    let mask: u64 = 1 << LEFT_DOWN | 1 << LEFT_DRAGGED | 1 << TABLET_PROXIMITY;
    // SAFETY: the class method takes a mask and a block of this shape. The
    // application keeps the monitor for as long as it runs.
    let monitor: *mut AnyObject = unsafe {
        msg_send![
            class!(NSEvent),
            addLocalMonitorForEventsMatchingMask: mask,
            handler: &*handler
        ]
    };
    if monitor.is_null() {
        log::warn!("pen pressure is not available");
    }
}

/// On Windows a hook reads the messages of a pen on their way to the window.
#[cfg(windows)]
pub fn watch() {
    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::Input::Pointer::{
        GetPointerPenInfo, GetPointerType, POINTER_PEN_INFO,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, HC_ACTION, MSG, PEN_FLAG_ERASER, PEN_FLAG_INVERTED, PT_PEN,
        SetWindowsHookExW, WH_GETMESSAGE, WM_KEYDOWN, WM_POINTERDOWN, WM_POINTERUP,
        WM_POINTERUPDATE,
    };

    /// The pressure Windows gives a pen goes to this, its lean to a right
    /// angle.
    const MOST: (f32, f32) = (1024., 90.);

    unsafe extern "system" fn read(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        // SAFETY: for this code the system hands over a live message, and the
        // pen's state is asked for the pointer that message names.
        unsafe {
            if code == HC_ACTION as i32 {
                let message = &*(lparam as *const MSG);
                let pointer = (message.wParam & 0xFFFF) as u32;
                match message.message {
                    WM_POINTERDOWN | WM_POINTERUPDATE => {
                        let mut kind = 0;
                        let mut pen: POINTER_PEN_INFO = std::mem::zeroed();
                        if GetPointerType(pointer, &mut kind) != 0
                            && kind == PT_PEN
                            && GetPointerPenInfo(pointer, &mut pen) != 0
                        {
                            let lean = (pen.tiltX as f32).hypot(pen.tiltY as f32);
                            note(pen.pressure as f32 / MOST.0, lean / MOST.1);
                            let other_end = pen.penFlags & (PEN_FLAG_ERASER | PEN_FLAG_INVERTED);
                            ERASER.store(other_end != 0, Ordering::Relaxed);
                        }
                    }
                    WM_POINTERUP => {
                        note(1., 0.);
                        ERASER.store(false, Ordering::Relaxed);
                    }
                    WM_KEYDOWN => super::media::note_key(message.wParam as u16),
                    _ => {}
                }
            }
            CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
        }
    }

    // SAFETY: the hook is for this thread alone and lives as long as it.
    let hook = unsafe {
        SetWindowsHookExW(
            WH_GETMESSAGE,
            Some(read),
            std::ptr::null_mut(),
            GetCurrentThreadId(),
        )
    };
    if hook.is_null() {
        log::warn!("pen pressure is not available");
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
pub fn watch() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pen_is_held_to_its_range_and_a_mouse_presses_fully() {
        note(1.7, -0.2);
        assert_eq!((pressure(), lean(), is_eraser()), (1., 0., false));
    }
}
