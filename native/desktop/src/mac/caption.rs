//! The title bar colour of the app windows.

use tauri::{Theme, TitleBarStyle, WebviewWindow, window::Color};

/// Paint the title bar of a window with an RGB colour (0xRRGGBB). The title
/// bar is transparent and shows the window background. The title text is
/// black or white, for contrast.
pub fn paint(window: &WebviewWindow, rgb: u32) {
    let (red, green, blue) = ((rgb >> 16) & 0xff, (rgb >> 8) & 0xff, rgb & 0xff);
    // The perceived brightness (ITU-R BT.601 weights).
    let light = red * 299 + green * 587 + blue * 114 > 150_000;
    let _ = window.set_title_bar_style(TitleBarStyle::Transparent);
    let _ = window.set_background_color(Some(Color(red as u8, green as u8, blue as u8, 255)));
    let _ = window.set_theme(Some(if light { Theme::Light } else { Theme::Dark }));
}

/// Give the title bar the colours of the macOS theme again.
pub fn reset(window: &WebviewWindow) {
    let _ = window.set_title_bar_style(TitleBarStyle::Visible);
    let _ = window.set_background_color(None);
    let _ = window.set_theme(None);
}
