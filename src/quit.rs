//! Quitting asked for outside the window: from the Dock, by logging out, by
//! shutting down or by another program. The system asks first, and GPUI leaves
//! the answer to it, which is a yes: unsaved changes would be gone without a
//! question. So the window gives the answer.

use gpui_kit::Window;
use std::cell::{Cell, RefCell};

type MayQuit = Box<dyn Fn() -> Option<bool>>;

// Only the thread of the window is asked.
thread_local! {
    static MAY_QUIT: RefCell<Option<MayQuit>> = const { RefCell::new(None) };
    /// Asked while the window could not answer.
    static WAITS: Cell<bool> = const { Cell::new(false) };
}

/// The answer for the system.
fn may_quit() -> bool {
    let may = MAY_QUIT.with_borrow(|may_quit| match may_quit {
        Some(may_quit) => may_quit(),
        None => Some(true),
    });
    if may.is_none() {
        WAITS.set(true);
    }
    may == Some(true)
}

/// Whether quitting was asked for since the last call while the window could
/// not answer: now it has to.
pub fn take() -> bool {
    WAITS.take()
}

/// Ask `may_quit` whenever the system wants to quit the app; it says nothing
/// while the window can't answer. Call it once the event loop runs.
pub fn watch(window: &Window, may_quit: impl Fn() -> Option<bool> + 'static) {
    MAY_QUIT.set(Some(Box::new(may_quit)));
    if !system::listen(window) {
        log::error!("the system will quit Pixelforge without asking about unsaved changes");
    }
}

/// macOS asks the application's delegate, and GPUI's has no answer.
#[cfg(target_os = "macos")]
mod system {
    use gpui_kit::Window;
    use objc2::ffi;
    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::{class, msg_send, sel};

    /// Values of NSApplicationTerminateReply.
    pub const CANCEL: usize = 0;
    pub const NOW: usize = 1;

    extern "C-unwind" fn should_terminate(_: &AnyObject, _: Sel, _: *mut AnyObject) -> usize {
        if super::may_quit() { NOW } else { CANCEL }
    }

    /// Give the class the answer. Says whether it had none before.
    pub fn add_answer(delegate: &AnyClass) -> bool {
        type Answer = extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> usize;
        // SAFETY: the types name what `should_terminate` takes and gives back:
        // an unsigned 64-bit number, the object, the selector and the sender.
        unsafe {
            ffi::class_addMethod(
                std::ptr::from_ref(delegate).cast_mut(),
                sel!(applicationShouldTerminate:),
                std::mem::transmute::<Answer, Imp>(should_terminate),
                c"Q@:@".as_ptr(),
            )
            .as_bool()
        }
    }

    pub fn listen(_: &Window) -> bool {
        // SAFETY: the shared application exists while the event loop runs, and
        // its delegate lives as long as it does.
        let delegate: Option<&AnyObject> = unsafe {
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            msg_send![app, delegate]
        };
        delegate.is_some_and(|delegate| add_answer(delegate.class()))
    }
}

/// Windows asks every window with a message, and GPUI's passes it back to the
/// system.
#[cfg(windows)]
mod system {
    use gpui_kit::Window;
    use std::cell::Cell;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::Shutdown::{
        ShutdownBlockReasonCreate, ShutdownBlockReasonDestroy,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, GWLP_WNDPROC, SetWindowLongPtrW, WM_ENDSESSION, WM_QUERYENDSESSION,
        WNDPROC,
    };

    /// Windows shows it next to the program that holds up the shutdown.
    pub const WHY: &str = "The picture has unsaved changes";

    thread_local! {
        /// What took the messages of the window before.
        static BEFORE: Cell<WNDPROC> = const { Cell::new(None) };
    }

    unsafe extern "system" fn answer(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match message {
            WM_QUERYENDSESSION => {
                let may = super::may_quit();
                hold(window, !may);
                return LRESULT::from(may);
            }
            // The shutdown was called off.
            WM_ENDSESSION if wparam == 0 => hold(window, false),
            _ => {}
        }
        // SAFETY: the message goes on as it came to what took it before.
        unsafe { CallWindowProcW(BEFORE.get(), window, message, wparam, lparam) }
    }

    /// Tell Windows why the shutdown has to wait, or that it doesn't.
    fn hold(window: HWND, waits: bool) {
        // SAFETY: the window is alive while it takes a message, and Windows
        // copies the text, which ends in a zero.
        unsafe {
            if waits {
                let why: Vec<u16> = WHY.encode_utf16().chain([0]).collect();
                ShutdownBlockReasonCreate(window, why.as_ptr());
            } else {
                ShutdownBlockReasonDestroy(window);
            }
        }
    }

    /// Take the messages of a window before anything else does.
    pub fn listen_to(window: HWND) -> bool {
        type Procedure = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;
        let answer: Procedure = answer;
        // SAFETY: `answer` is a window procedure and lives as long as the
        // program. The number that comes back is the one from before.
        unsafe {
            let before = SetWindowLongPtrW(window, GWLP_WNDPROC, answer as usize as isize);
            BEFORE.set(std::mem::transmute::<isize, WNDPROC>(before));
            before != 0
        }
    }

    pub fn listen(window: &Window) -> bool {
        crate::window_frame::handle_of(window).is_some_and(listen_to)
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod system {
    pub fn listen(_: &gpui_kit::Window) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    /// An answer that can be changed, as the window's does.
    fn answers(first: Option<bool>) -> Rc<Cell<Option<bool>>> {
        let answer = Rc::new(Cell::new(first));
        let given = answer.clone();
        MAY_QUIT.set(Some(Box::new(move || given.get())));
        answer
    }

    #[test]
    fn a_question_the_window_could_not_answer_waits() {
        assert!(may_quit(), "without a window nothing is in the way");
        let answer = answers(Some(false));
        assert!(!may_quit() && !take(), "the window has answered");
        answer.set(None);
        assert!(!may_quit());
        assert!(take() && !take(), "it is asked again, once");
        answer.set(Some(true));
        assert!(may_quit());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_delegate_gives_the_answer_of_the_window() {
        use super::system::{CANCEL, NOW, add_answer};
        use objc2::rc::Retained;
        use objc2::runtime::{AnyObject, ClassBuilder};
        use objc2::{class, msg_send};

        let builder = ClassBuilder::new(c"PixelforgeTestDelegate", class!(NSObject)).unwrap();
        let class = builder.register();
        assert!(add_answer(class));
        assert!(!add_answer(class), "the first answer stays");

        // SAFETY: a plain object of the class made above, asked the way
        // NSApplication asks its delegate.
        let delegate: Retained<AnyObject> = unsafe { msg_send![class, new] };
        let ask = || -> usize {
            unsafe {
                msg_send![&*delegate, applicationShouldTerminate: std::ptr::null_mut::<AnyObject>()]
            }
        };
        let answer = answers(Some(false));
        assert_eq!(ask(), CANCEL);
        answer.set(Some(true));
        assert_eq!(ask(), NOW);
    }

    #[cfg(windows)]
    #[test]
    fn a_shutdown_waits_for_the_window_and_says_why() {
        use super::system::{WHY, listen_to};
        use std::ptr::{null, null_mut};
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::System::Shutdown::ShutdownBlockReasonQuery;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, GetWindowTextLengthW, SendMessageW, SetWindowTextW,
            WM_ENDSESSION, WM_QUERYENDSESSION,
        };

        /// What Windows would show, nothing when no reason was given.
        fn reason(window: HWND) -> String {
            let mut text = [0u16; 256];
            let mut length = text.len() as u32;
            // SAFETY: the buffer is as long as its length says.
            unsafe { ShutdownBlockReasonQuery(window, text.as_mut_ptr(), &mut length) };
            let words = text.iter().take_while(|letter| **letter != 0);
            String::from_utf16_lossy(&words.copied().collect::<Vec<_>>())
        }

        let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
        // SAFETY: a hidden window of a class the system has, used and closed on
        // this thread; the messages take no pointers.
        unsafe {
            let class = wide("STATIC");
            let window = CreateWindowExW(
                0,
                class.as_ptr(),
                null(),
                0,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            assert!(!window.is_null());
            assert!(listen_to(window));
            let ask = || SendMessageW(window, WM_QUERYENDSESSION, 0, 0);

            let answer = answers(Some(false));
            assert_eq!(ask(), 0);
            assert_eq!(reason(window), WHY);
            SendMessageW(window, WM_ENDSESSION, 0, 0);
            assert_eq!(reason(window), "", "the shutdown was called off");
            assert_eq!(ask(), 0);
            answer.set(Some(true));
            assert_eq!(ask(), 1);
            assert_eq!(reason(window), "");

            let title = wide("a.png");
            SetWindowTextW(window, title.as_ptr());
            assert_eq!(
                GetWindowTextLengthW(window),
                5,
                "the rest goes on as before"
            );
            DestroyWindow(window);
        }
    }
}
