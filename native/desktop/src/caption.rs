//! The title bar colour of the app windows.

use tauri::WebviewWindow;
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DwmSetWindowAttribute,
};

/// Paint the title bar and the border of a window with an RGB colour
/// (0xRRGGBB). The title text is black or white, for contrast. Windows 10 does
/// not support these attributes and keeps its own colours.
pub fn paint(window: &WebviewWindow, rgb: u32) {
    let Ok(hwnd) = window.hwnd() else { return };
    let (red, green, blue) = ((rgb >> 16) & 0xff, (rgb >> 8) & 0xff, rgb & 0xff);
    // COLORREF is 0x00BBGGRR.
    let caption = (blue << 16) | (green << 8) | red;
    // The relative luminance in integer form (ITU-R BT.601 weights).
    let light = red * 299 + green * 587 + blue * 114 > 150_000;
    let text: u32 = if light { 0x000000 } else { 0xffffff };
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
