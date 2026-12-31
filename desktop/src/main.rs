//! The desktop shell. It loads the web UI bundle in one window with the
//! `@opendefence/native` plugins.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(debug_assertions)]
mod e2e;

use opendefence_native_desktop as native;
use tauri::{LogicalSize, WebviewUrl, WebviewWindowBuilder};

/// Room for two rows of product cards in the deployment pages.
const SIZE: LogicalSize<f64> = LogicalSize::new(1440.0, 1000.0);
/// The part of the screen that the window can use at most.
const SCREEN_SHARE: f64 = 0.9;

fn main() {
    tauri::Builder::default()
        // A second start of the program, such as for an odenroll: link, goes to
        // the running app.
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            native::receive_links(app, args);
        }))
        .invoke_handler(native::handler())
        .setup(|app| {
            native::manage(app)?;
            // A smaller screen gets a smaller window.
            let size = app
                .primary_monitor()?
                .map(|monitor| {
                    let screen: LogicalSize<f64> =
                        monitor.work_area().size.to_logical(monitor.scale_factor());
                    LogicalSize::new(
                        SIZE.width.min(screen.width * SCREEN_SHARE),
                        SIZE.height.min(screen.height * SCREEN_SHARE),
                    )
                })
                .unwrap_or(SIZE);
            let main = WebviewWindowBuilder::new(app, native::MAIN_WINDOW, WebviewUrl::default())
                .title("OpenDefence")
                .background_color(native::BACKGROUND)
                .inner_size(size.width, size.height)
                .min_inner_size(800.0, 600.0)
                .center()
                .initialization_script(native::INIT_SCRIPT)
                .build()?;
            native::dark_web_view(&main);
            #[cfg(debug_assertions)]
            e2e::listen(app.handle());
            native::register_link_scheme();
            native::receive_links(app.handle(), std::env::args());
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("the app could not start")
        .run(|_app, _event| {
            // macOS gives an odenroll: link to the running app as an event.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Opened { urls } = _event {
                native::receive_links(_app, urls.into_iter().map(String::from));
            }
        });
}
