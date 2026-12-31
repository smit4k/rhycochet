//! What the window shows while everything else is loading. Getting the GPU ready
//! is a large part of that, so this is painted by Windows itself.

use glam::Vec4;
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    ANTIALIASED_QUALITY, AddFontMemResourceEx, CLIP_DEFAULT_PRECIS, CreateFontW, CreateSolidBrush,
    DEFAULT_CHARSET, DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteObject, DrawTextW,
    FW_NORMAL, FillRect, GdiFlush, GetDC, OUT_DEFAULT_PRECIS, ReleaseDC, SelectObject, SetBkMode,
    SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

use crate::ui::{REGULAR_FONT, theme};

const TEXT: &str = "Initializing…";
const TEXT_SIZE: f64 = 15.0;

/// Shows a window that is hidden, with this already in it. Without that it would
/// be white until the first frame is drawn.
pub fn show(window: &Window) {
    let handle = window.window_handle().map(|handle| handle.as_raw());
    let Ok(RawWindowHandle::Win32(handle)) = handle else {
        return window.set_visible(true);
    };
    let handle = handle.hwnd.get() as HWND;
    // Nothing can be painted in a hidden window, so it is shown without being
    // on the screen yet.
    set_cloaked(handle, true);
    window.set_visible(true);
    paint(handle, window.scale_factor());
    set_cloaked(handle, false);
}

fn set_cloaked(window: HWND, cloaked: bool) {
    let cloaked = i32::from(cloaked);
    let size = size_of_val(&cloaked) as u32;
    // SAFETY: this is a value of the type that it takes, along with its size. If
    // it fails then the window is only white for a moment.
    unsafe {
        DwmSetWindowAttribute(
            window,
            DWMWA_CLOAK as u32,
            (&raw const cloaked).cast(),
            size,
        )
    };
}

fn paint(window: HWND, scale: f64) {
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<_>>();
    let (text, font_name) = (wide(TEXT), wide("Geist"));
    let height = -(TEXT_SIZE * scale).round() as i32;
    // SAFETY: the strings end with a zero and live for long enough, and
    // everything made here is only deleted once nothing uses it.
    unsafe {
        let mut fonts = 0;
        // Only we can use it, and it goes away by itself when we close.
        AddFontMemResourceEx(
            REGULAR_FONT.as_ptr().cast(),
            REGULAR_FONT.len() as u32,
            std::ptr::null(),
            &raw mut fonts,
        );
        let context = GetDC(window);
        let mut area = RECT::default();
        GetClientRect(window, &raw mut area);
        let background = CreateSolidBrush(colour(theme::BACKGROUND));
        FillRect(context, &raw const area, background);
        DeleteObject(background);

        let font = CreateFontW(
            height,
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET.into(),
            OUT_DEFAULT_PRECIS.into(),
            CLIP_DEFAULT_PRECIS.into(),
            ANTIALIASED_QUALITY.into(),
            0,
            font_name.as_ptr(),
        );
        let previous = SelectObject(context, font);
        SetBkMode(context, TRANSPARENT as i32);
        SetTextColor(context, colour(theme::MUTED));
        let format = DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;
        DrawTextW(context, text.as_ptr(), -1, &raw mut area, format);
        SelectObject(context, previous);
        DeleteObject(font);
        ReleaseDC(window, context);
        GdiFlush();
    }
}

/// Windows has blue first.
fn colour(colour: Vec4) -> u32 {
    let [r, g, b, _] = (colour * 255.0).round().to_array().map(|part| part as u32);
    b << 16 | g << 8 | r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours() {
        assert_eq!(colour(Vec4::new(1.0, 0.0, 0.2, 1.0)), 0x33_00_ff);
    }
}
