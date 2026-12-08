//! The title bar colour of the app windows.
//!
//! GTK draws the title bar on Wayland, so a CSS class on the window colours it.
//! Where the window manager draws the title bar, as on some X11 desktops, the
//! windows keep the colours of the desktop theme.

use std::{cell::RefCell, collections::HashSet};

use gtk::{
    CssProvider, STYLE_PROVIDER_PRIORITY_APPLICATION,
    prelude::{CssProviderExt, GtkWindowExt, StyleContextExt, WidgetExt},
};
use tauri::WebviewWindow;

const PREFIX: &str = "od-caption-";

thread_local! {
    /// The colours that have a style for the screen. GTK runs on the main thread.
    static STYLED: RefCell<HashSet<u32>> = RefCell::new(HashSet::new());
}

/// The CSS for the title bar of a window with this class and colour.
fn css(class: &str, rgb: u32) -> String {
    let (red, green, blue) = ((rgb >> 16) & 0xff, (rgb >> 8) & 0xff, rgb & 0xff);
    // The perceived brightness (ITU-R BT.601 weights).
    let light = red * 299 + green * 587 + blue * 114 > 150_000;
    let text = if light { "#000000" } else { "#ffffff" };
    format!(
        "window.{class} headerbar.titlebar, window.{class} headerbar.titlebar:backdrop {{ \
           background: #{rgb:06x}; background-image: none; border-color: #{rgb:06x}; \
           box-shadow: none; color: {text}; }} \
         window.{class} headerbar.titlebar * {{ color: {text}; -gtk-icon-shadow: none; }}"
    )
}

/// Set the class of a colour on the window, or no class. Run on the main thread.
fn set(window: &WebviewWindow, rgb: Option<u32>) {
    let window = window.clone();
    let _ = window.clone().run_on_main_thread(move || {
        let Ok(gtk_window) = window.gtk_window() else {
            return;
        };
        let style = gtk_window.style_context();
        for class in style.list_classes() {
            if class.starts_with(PREFIX) {
                style.remove_class(&class);
            }
        }
        let Some(rgb) = rgb else { return };
        let class = format!("{PREFIX}{rgb:06x}");
        let new = STYLED.with(|styled| styled.borrow_mut().insert(rgb));
        if new && let Some(screen) = GtkWindowExt::screen(&gtk_window) {
            let provider = CssProvider::new();
            if provider
                .load_from_data(css(&class, rgb).as_bytes())
                .is_err()
            {
                return;
            }
            gtk::StyleContext::add_provider_for_screen(
                &screen,
                &provider,
                STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
        style.add_class(&class);
    });
}

/// Paint the title bar of a window with an RGB colour (0xRRGGBB). The title
/// text is black or white, for contrast.
pub fn paint(window: &WebviewWindow, rgb: u32) {
    set(window, Some(rgb & 0xff_ffff));
}

/// Give the title bar the colours of the desktop theme again.
pub fn reset(window: &WebviewWindow) {
    set(window, None);
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_light_colour_gets_black_text() {
        assert!(super::css("c", 0xffd700).contains("color: #000000"));
        assert!(super::css("c", 0x1a2b3c).contains("background: #1a2b3c"));
        assert!(super::css("c", 0x1a2b3c).contains("color: #ffffff"));
    }
}
