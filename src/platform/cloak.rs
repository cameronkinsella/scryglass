//! Hides the white flash of a new window.
//!
//! Windows shows a new window filled with white until the app draws into it. A
//! cloaked window counts as shown, so it can draw, but stays off the screen.

use std::ptr::{null, null_mut};
use std::time::Duration;

use iced::window::raw_window_handle::RawWindowHandle;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmFlush, DwmSetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{RDW_INTERNALPAINT, RedrawWindow};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::WM_PAINT;

/// The longest a window stays cloaked, so one that never draws still appears.
const TIMEOUT: Duration = Duration::from_secs(1);

const SUBCLASS_ID: usize = 1;

/// Cloak a window that has not been shown yet.
pub fn cloak(window: &dyn iced::window::Window) {
    if let Some(hwnd) = hwnd(window) {
        cloak_for(hwnd, TIMEOUT);
    }
}

/// Uncloak the window after its next frame. Must run on the window's thread.
pub fn uncloak_after_frame(window: &dyn iced::window::Window) {
    if let Some(hwnd) = hwnd(window) {
        uncloak_after_paint(hwnd);
    }
}

fn hwnd(window: &dyn iced::window::Window) -> Option<HWND> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as HWND),
        _ => None,
    }
}

/// Best effort: if Windows refuses, the window opens with the flash.
fn set_cloaked(hwnd: HWND, cloaked: bool) {
    let value = i32::from(cloaked);
    // SAFETY: the attribute takes a BOOL, which `value` is, and a stale window
    // handle only makes the call fail.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_CLOAK as u32,
            (&raw const value).cast(),
            size_of_val(&value) as u32,
        )
    };
}

fn cloak_for(hwnd: HWND, timeout: Duration) {
    set_cloaked(hwnd, true);
    // On its own thread, so it works even when the window's thread is stuck.
    let hwnd = hwnd as usize;
    std::thread::spawn(move || {
        std::thread::sleep(timeout);
        set_cloaked(hwnd as HWND, false);
    });
}

fn uncloak_after_paint(hwnd: HWND) {
    // SAFETY: the handle is a live window of this thread, and `on_message` is
    // a plain function that outlives it.
    unsafe {
        if SetWindowSubclass(hwnd, Some(on_message), SUBCLASS_ID, 0) == 0 {
            set_cloaked(hwnd, false);
            return;
        }
        // The frame may already be drawn, so ask for another.
        RedrawWindow(hwnd, null(), null_mut(), RDW_INTERNALPAINT);
    }
}

/// iced draws and presents while handling `WM_PAINT`, so the frame is on its
/// way once that returns.
///
/// # Safety
///
/// Only for `SetWindowSubclass`, which passes valid message arguments.
unsafe extern "system" fn on_message(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    // SAFETY: forwards the arguments Windows passed in.
    let result = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
    if message == WM_PAINT {
        // SAFETY: removes the subclass this function was installed as.
        unsafe { RemoveWindowSubclass(hwnd, Some(on_message), SUBCLASS_ID) };
        let hwnd = hwnd as usize;
        std::thread::spawn(move || {
            // Each flush waits for one screen update. One can finish just
            // before the frame arrives, two cannot.
            // SAFETY: takes no arguments.
            unsafe {
                DwmFlush();
                DwmFlush();
            }
            set_cloaked(hwnd as HWND, false);
        });
    }
    result
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, SendMessageW, WS_POPUP,
    };
    use windows_sys::w;

    use super::*;

    /// A window that is never shown.
    struct TestWindow(HWND);

    impl TestWindow {
        fn new() -> Self {
            // SAFETY: a system window class with no parent, menu or data.
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    w!("STATIC"),
                    null(),
                    WS_POPUP,
                    0,
                    0,
                    10,
                    10,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null(),
                )
            };
            assert!(!hwnd.is_null());
            Self(hwnd)
        }

        fn is_cloaked(&self) -> bool {
            let mut value = 0u32;
            // SAFETY: the attribute writes one DWORD into `value`.
            let result = unsafe {
                DwmGetWindowAttribute(self.0, DWMWA_CLOAKED as u32, (&raw mut value).cast(), 4)
            };
            assert_eq!(result, 0);
            value != 0
        }

        /// Wait without handling messages, as a stuck window thread would.
        fn uncloaks_within(&self, limit: Duration) -> bool {
            let start = Instant::now();
            while start.elapsed() < limit {
                if !self.is_cloaked() {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            false
        }
    }

    impl Drop for TestWindow {
        fn drop(&mut self) {
            // SAFETY: created by this thread and destroyed once.
            unsafe { DestroyWindow(self.0) };
        }
    }

    #[test]
    fn a_stuck_window_uncloaks_by_itself() {
        let window = TestWindow::new();
        cloak_for(window.0, Duration::from_millis(300));
        assert!(window.is_cloaked());
        assert!(window.uncloaks_within(Duration::from_secs(5)));
    }

    #[test]
    fn a_window_stays_cloaked_until_it_paints() {
        let window = TestWindow::new();
        cloak_for(window.0, Duration::from_secs(60));
        uncloak_after_paint(window.0);
        assert!(!window.uncloaks_within(Duration::from_millis(200)));

        // SAFETY: a live window of this thread.
        unsafe { SendMessageW(window.0, WM_PAINT, 0, 0) };
        assert!(window.uncloaks_within(Duration::from_secs(5)));
    }
}
