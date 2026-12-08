//! A test door for debug builds. A test script sends JavaScript to a window of
//! the app and reads the result, because macOS has no WebDriver for the web
//! views of an app. Release builds do not contain this module.
//!
//! The door opens only when `OPENDEFENCE_E2E_PORT` is set. It listens on the
//! loopback address. Each line of a connection is one JSON request:
//!
//! - `{"window": "main", "js": "document.title"}` gives the value of the
//!   expression as JSON text.
//! - `{"window": "deployment", "close": true}` closes the window, as the
//!   close button does.
//! - `{}` gives the labels of the windows and whether each window is visible.

use std::{
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    time::Duration,
};

use serde_json::{Value, json};
use tauri::{AppHandle, Manager};

pub fn listen(app: &AppHandle) {
    let Some(port) = std::env::var("OPENDEFENCE_E2E_PORT")
        .ok()
        .and_then(|port| port.parse::<u16>().ok())
    else {
        return;
    };
    let Ok(listener) = TcpListener::bind(("127.0.0.1", port)) else {
        eprintln!("The test door could not listen on port {port}.");
        return;
    };
    let app = app.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let app = app.clone();
            std::thread::spawn(move || serve(&app, stream));
        }
    });
}

fn serve(app: &AppHandle, stream: TcpStream) {
    let Ok(mut output) = stream.try_clone() else {
        return;
    };
    for line in BufReader::new(stream).lines().map_while(Result::ok) {
        let reply = answer(app, &line).unwrap_or_else(|error| json!({ "error": error }));
        if writeln!(output, "{reply}").is_err() {
            return;
        }
    }
}

fn answer(app: &AppHandle, line: &str) -> Result<Value, String> {
    let request: Value = serde_json::from_str(line).map_err(|error| error.to_string())?;
    let Some(label) = request["window"].as_str() else {
        let windows: Vec<Value> = app
            .webview_windows()
            .into_iter()
            .map(|(label, window)| {
                json!({
                    "label": label,
                    "visible": window.is_visible().unwrap_or(false),
                    "title": window.title().unwrap_or_default(),
                    "url": window.url().map(|url| url.to_string()).unwrap_or_default(),
                })
            })
            .collect();
        return Ok(json!({ "windows": windows }));
    };
    let window = app
        .get_webview_window(label)
        .ok_or_else(|| format!("no window {label}"))?;
    if request["close"] == true {
        window.close().map_err(|error| error.to_string())?;
        return Ok(json!({ "closed": label }));
    }
    let js = request["js"].as_str().ok_or("no js")?;
    let (result, reply) = mpsc::channel();
    window
        .eval_with_callback(js, move |value| {
            let _ = result.send(value);
        })
        .map_err(|error| error.to_string())?;
    let value = reply
        .recv_timeout(Duration::from_secs(20))
        .map_err(|_| "the script gave no result")?;
    Ok(json!({ "result": serde_json::from_str::<Value>(&value).unwrap_or(Value::String(value)) }))
}
