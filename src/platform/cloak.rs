//! Hides the white flash of a new window.
//!
//! Windows fills a new window with white and shows it before the app can draw.
//! There is nothing to draw on until the window is shown, so it is shown
//! cloaked, which keeps it off the screen, and painted over first.

use std::ptr::{null, null_mut};

use iced::Color;
use iced::window::raw_window_handle::RawWindowHandle;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    CreateSolidBrush, DeleteObject, FillRect, GdiFlush, GetDC, RDW_INTERNALPAINT, RedrawWindow,
    ReleaseDC,
};
use windows_sys::Win32::UI::Controls::{
    BPBF_TOPDOWNDIB, BeginBufferedPaint, BufferedPaintInit, BufferedPaintSetAlpha,
    BufferedPaintUnInit, EndBufferedPaint,
};
use windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect;

/// Keep a window that has not been shown yet off the screen.
pub fn cloak(window: &dyn iced::window::Window) {
    if let Some(hwnd) = hwnd(window) {
        set_cloaked(hwnd, true);
    }
}

/// Put the window on the screen.
pub fn uncloak(window: &dyn iced::window::Window) {
    if let Some(hwnd) = hwnd(window) {
        set_cloaked(hwnd, false);
    }
}

/// Paint a shown window with `color` until the app draws its next frame, which
/// this asks for. A resize brings the white back.
pub fn fill(window: &dyn iced::window::Window, color: Color) {
    if let Some(hwnd) = hwnd(window) {
        fill_hwnd(hwnd, color);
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

/// Best effort, like [`set_cloaked`].
///
/// The graphics driver can make the window respect alpha, which a plain fill
/// leaves at zero, so it would be see-through. Buffered painting can set it.
fn fill_hwnd(hwnd: HWND, color: Color) {
    let [r, g, b, _] = color.into_rgba8();
    // SAFETY: everything acquired here is released here, and the buffer is only
    // used when Windows returned one.
    unsafe {
        let mut rect = std::mem::zeroed();
        GetClientRect(hwnd, &mut rect);
        let dc = GetDC(hwnd);
        BufferedPaintInit();
        let mut buffer_dc = null_mut();
        let buffer = BeginBufferedPaint(dc, &rect, BPBF_TOPDOWNDIB, null(), &mut buffer_dc);
        if buffer != 0 {
            let brush = CreateSolidBrush(u32::from_le_bytes([r, g, b, 0]));
            FillRect(buffer_dc, &rect, brush);
            DeleteObject(brush);
            BufferedPaintSetAlpha(buffer, &rect, 255);
            EndBufferedPaint(buffer, 1);
        }
        BufferedPaintUnInit();
        ReleaseDC(hwnd, dc);
        // Windows batches drawing calls, so make sure these are done.
        GdiFlush();
        // This may have covered a frame the app already drew.
        RedrawWindow(hwnd, null(), null_mut(), RDW_INTERNALPAINT);
    }
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    use windows_sys::Win32::Graphics::Gdi::{
        BITMAPINFO, BitBlt, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC,
        RDW_NOINTERNALPAINT, RDW_VALIDATE, SRCCOPY, SelectObject,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, MSG, PM_NOREMOVE, PeekMessageW, SW_SHOWNOACTIVATE,
        ShowWindow, WM_PAINT, WS_EX_TOOLWINDOW, WS_POPUP,
    };
    use windows_sys::w;

    use super::*;

    /// A small window with no taskbar button. It starts hidden.
    struct TestWindow(HWND);

    impl TestWindow {
        fn new() -> Self {
            // SAFETY: a system window class with no parent, menu or data.
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW,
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

        /// Whether Windows is about to ask the window to draw.
        fn redraw_pending(&self) -> bool {
            // SAFETY: `message` is a valid place for the result.
            unsafe {
                let mut message: MSG = std::mem::zeroed();
                PeekMessageW(&mut message, self.0, WM_PAINT, WM_PAINT, PM_NOREMOVE) != 0
            }
        }

        /// A pixel of the window as blue, green, red and alpha.
        fn pixel(&self) -> [u8; 4] {
            // SAFETY: a zeroed header with these fields describes a one pixel
            // bitmap, `bits` points to it until it is deleted, and everything
            // acquired here is released here.
            unsafe {
                let mut info: BITMAPINFO = std::mem::zeroed();
                info.bmiHeader.biSize = size_of_val(&info.bmiHeader) as u32;
                info.bmiHeader.biWidth = 1;
                info.bmiHeader.biHeight = 1;
                info.bmiHeader.biPlanes = 1;
                info.bmiHeader.biBitCount = 32;
                let mut bits = null_mut();
                let bitmap =
                    CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
                assert!(!bitmap.is_null());
                let window = GetDC(self.0);
                let copy = CreateCompatibleDC(window);
                let old = SelectObject(copy, bitmap);
                BitBlt(copy, 0, 0, 1, 1, window, 5, 5, SRCCOPY);
                GdiFlush();
                let pixel = bits.cast::<[u8; 4]>().read();
                SelectObject(copy, old);
                DeleteObject(bitmap);
                DeleteDC(copy);
                ReleaseDC(self.0, window);
                pixel
            }
        }
    }

    impl Drop for TestWindow {
        fn drop(&mut self) {
            // SAFETY: created by this thread and destroyed once.
            unsafe { DestroyWindow(self.0) };
        }
    }

    #[test]
    fn cloaking_can_be_turned_on_and_off() {
        let window = TestWindow::new();
        assert!(!window.is_cloaked());
        set_cloaked(window.0, true);
        assert!(window.is_cloaked());
        set_cloaked(window.0, false);
        assert!(!window.is_cloaked());
    }

    #[test]
    fn a_cloaked_window_is_painted_opaque() {
        let window = TestWindow::new();
        set_cloaked(window.0, true);
        // SAFETY: a live window of this thread.
        unsafe { ShowWindow(window.0, SW_SHOWNOACTIVATE) };
        fill_hwnd(window.0, Color::from_rgb8(12, 34, 56));
        assert_eq!(window.pixel(), [56, 34, 12, 255]);
        assert!(window.is_cloaked());
    }

    #[test]
    fn painting_asks_the_app_to_draw_again() {
        let window = TestWindow::new();
        // SAFETY: a live window of this thread.
        unsafe {
            ShowWindow(window.0, SW_SHOWNOACTIVATE);
            // The app has drawn, so nothing is due.
            let drawn = RDW_VALIDATE | RDW_NOINTERNALPAINT;
            RedrawWindow(window.0, null(), null_mut(), drawn);
        }
        assert!(!window.redraw_pending());
        fill_hwnd(window.0, Color::BLACK);
        assert!(window.redraw_pending());
    }
}
