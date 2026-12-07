//! The desktop shell. It loads the web UI bundle in one window with the
//! `@opendefence/native` plugins.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use opendefence_native_desktop as native;
use tauri::{WebviewUrl, WebviewWindowBuilder};

fn main() {
    tauri::Builder::default()
        .invoke_handler(native::handler())
        .setup(|app| {
            native::manage(app)?;
            WebviewWindowBuilder::new(app, native::MAIN_WINDOW, WebviewUrl::default())
                .title("OpenDefence")
                .inner_size(480.0, 860.0)
                .min_inner_size(360.0, 560.0)
                .initialization_script(native::INIT_SCRIPT)
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("the app could not start");
}
