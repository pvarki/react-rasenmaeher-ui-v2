//! The title bar colour of the app windows. GTK draws the title bar, and Tauri
//! cannot colour it, so the windows keep the colours of the desktop theme.

use tauri::WebviewWindow;

pub fn paint(_window: &WebviewWindow, _rgb: u32) {}

pub fn reset(_window: &WebviewWindow) {}
