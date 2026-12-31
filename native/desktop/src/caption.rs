//! The title bar colour of the app windows.

use tauri::WebviewWindow;
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_COLOR_DEFAULT, DWMWA_TEXT_COLOR,
    DwmSetWindowAttribute,
};

/// Paint the title bar and the border of a window with an RGB colour
/// (0xRRGGBB). The title text is black or white, for contrast. Windows 10 does
/// not support these attributes and keeps its own colours.
pub fn paint(window: &WebviewWindow, rgb: u32) {
    let (red, green, blue) = ((rgb >> 16) & 0xff, (rgb >> 8) & 0xff, rgb & 0xff);
    // COLORREF is 0x00BBGGRR.
    let caption = (blue << 16) | (green << 8) | red;
    // The perceived brightness (ITU-R BT.601 weights).
    let light = red * 299 + green * 587 + blue * 114 > 150_000;
    let text: u32 = if light { 0x000000 } else { 0xffffff };
    set(window, caption, text);
}

/// Give the title bar the colours of the Windows theme again.
pub fn reset(window: &WebviewWindow) {
    set(window, DWMWA_COLOR_DEFAULT, DWMWA_COLOR_DEFAULT);
}

fn set(window: &WebviewWindow, caption: u32, text: u32) {
    let Ok(hwnd) = window.hwnd() else { return };
    for (attribute, value) in [
        (DWMWA_CAPTION_COLOR, caption),
        (DWMWA_BORDER_COLOR, caption),
        (DWMWA_TEXT_COLOR, text),
    ] {
        // SAFETY: the window handle is live, and the value is a 4-byte COLORREF.
        unsafe {
            DwmSetWindowAttribute(
                hwnd.0,
                attribute as u32,
                (&raw const value).cast(),
                size_of::<u32>() as u32,
            );
        }
    }
}
