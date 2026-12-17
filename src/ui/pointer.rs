//! The colour under the pointer anywhere on the screen (spec PT-08): the
//! system's own loupe on macOS, the screen's pixels on Windows.

use gpui_kit::BackgroundExecutor;

/// The colour of the next place clicked, or `None` when that is called off.
#[cfg(target_os = "macos")]
pub fn pick_colour(_: BackgroundExecutor) -> impl Future<Output = Option<[u8; 3]>> {
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use std::sync::{Arc, Mutex};
    use std::task::{Poll, Waker};

    #[derive(Default)]
    struct Answer {
        colour: Option<Option<[u8; 3]>>,
        waker: Option<Waker>,
    }

    let answer = Arc::new(Mutex::new(Answer::default()));
    if !cfg!(test) {
        let told = answer.clone();
        let handler = RcBlock::new(move |colour: *mut AnyObject| {
            // SAFETY: the system hands over a live colour or nothing, on the
            // main thread; a colour that can't become sRGB is null again.
            let found = unsafe {
                let space: *mut AnyObject = msg_send![class!(NSColorSpace), sRGBColorSpace];
                let colour: *mut AnyObject = if colour.is_null() {
                    colour
                } else {
                    msg_send![colour, colorUsingColorSpace: space]
                };
                (!colour.is_null()).then(|| {
                    let red: f64 = msg_send![colour, redComponent];
                    let green: f64 = msg_send![colour, greenComponent];
                    let blue: f64 = msg_send![colour, blueComponent];
                    [red, green, blue].map(|part| (part.clamp(0., 1.) * 255.).round() as u8)
                })
            };
            let mut answer = told.lock().expect("no panic holds the lock");
            answer.colour = Some(found);
            if let Some(waker) = answer.waker.take() {
                waker.wake();
            }
        });
        // SAFETY: the class and its method exist since macOS 10.15; the sampler
        // keeps itself and the block until it has answered.
        unsafe {
            let sampler: Retained<AnyObject> = msg_send![class!(NSColorSampler), new];
            let () = msg_send![&*sampler, showSamplerWithSelectionHandler: &*handler];
        }
    } else if let Ok(mut answer) = answer.lock() {
        answer.colour = Some(Some([10, 20, 30]));
    }
    std::future::poll_fn(move |context| {
        let mut answer = answer.lock().expect("no panic holds the lock");
        match answer.colour {
            Some(colour) => Poll::Ready(colour),
            None => {
                answer.waker = Some(context.waker().clone());
                Poll::Pending
            }
        }
    })
}

/// Windows has no loupe of its own, so the mouse is watched until it presses.
#[cfg(windows)]
pub async fn pick_colour(executor: BackgroundExecutor) -> Option<[u8; 3]> {
    use std::time::Duration;
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;

    if cfg!(test) {
        return Some([10, 20, 30]);
    }
    // SAFETY: plain reads of the state of keys.
    let is_down = |key: u16| unsafe { GetAsyncKeyState(i32::from(key)) } < 0;
    // The press on the button that started this has to end first.
    while is_down(VK_LBUTTON) {
        executor.timer(Duration::from_millis(10)).await;
    }
    loop {
        if is_down(VK_ESCAPE) {
            return None;
        }
        if is_down(VK_LBUTTON) {
            let mut at = POINT { x: 0, y: 0 };
            // SAFETY: the screen's device context is released right after the
            // one pixel is read.
            let colour = unsafe {
                GetCursorPos(&mut at);
                let screen = GetDC(std::ptr::null_mut());
                let colour = GetPixel(screen, at.x, at.y);
                ReleaseDC(std::ptr::null_mut(), screen);
                colour
            };
            let [r, g, b, _] = colour.to_le_bytes();
            return Some([r, g, b]);
        }
        executor.timer(Duration::from_millis(10)).await;
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
pub async fn pick_colour(_: BackgroundExecutor) -> Option<[u8; 3]> {
    None
}
