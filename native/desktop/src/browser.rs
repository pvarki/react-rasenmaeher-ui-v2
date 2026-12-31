//! `DeploymentBrowser`: deployment pages in a second window.
//!
//! The window has the client certificate of the deployment and its own website
//! data folder. It has no bridge to the plugins: the commands answer the main
//! window only. While the deployment window is open, the main window is hidden.
//! The window menu has one item that returns to the deployment list, as the bar
//! does on Android and iOS.

#[cfg(not(target_os = "macos"))]
use std::path::PathBuf;
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::Duration,
};

#[cfg(windows)]
use base64::{Engine, engine::general_purpose::STANDARD};
use enrollment_core::{Deployment, EnrollmentError, SignInLink, confirm_probe, is_deployment_url};
use serde::Deserialize;
use serde_json::json;
#[cfg(windows)]
use tauri::webview::PlatformWebview;
#[cfg(windows)]
use tauri::webview::{Cookie, cookie::SameSite};
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Url, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
    menu::{Menu, MenuItem},
    webview::{NewWindowFeatures, NewWindowResponse, PageLoadEvent},
};
#[cfg(windows)]
use webview2_com::{
    ClientCertificateRequestedEventHandler, ExecuteScriptCompletedHandler,
    Microsoft::Web::WebView2::Win32::ICoreWebView2_5, take_pwstr,
};
#[cfg(windows)]
use windows_core::{HSTRING, Interface, PWSTR};

#[cfg(windows)]
use crate::wide;
use crate::{Answer, MAIN_WINDOW, PluginError, Store};

/// The label of the deployment window.
pub const WINDOW: &str = "deployment";
/// The event that the main window gets when the user closes the deployment window.
pub const CLOSED_EVENT: &str = "deployment-browser-closed";

/// The label start of the windows that deployment pages open with `target="_blank"`.
const POPUP: &str = "deployment-popup-";
static POPUPS: AtomicUsize = AtomicUsize::new(0);

/// The user agent of the deployment windows. WKWebView names no browser, and
/// the deployment web UI accepts only the browsers that it knows.
// shortcut: Use Safari's token until RMAPI recognizes the app user agent.
#[cfg(target_os = "macos")]
const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 \
                          (KHTML, like Gecko) Version/26.0 Safari/605.1.15";

/// The menu item that returns to the deployment list.
const DEPLOYMENTS_ITEM: &str = "deployments";

/// Schemes that never leave the app.
const LOCAL_SCHEMES: [&str; 8] = [
    "about",
    "blob",
    "content",
    "data",
    "file",
    "intent",
    "javascript",
    "vbscript",
];

/// A page that shows which identity the server sees, and the values that it must show.
#[derive(Deserialize)]
pub struct Probe {
    url: String,
    expect: HashMap<String, String>,
}

struct Flow {
    id: String,
    origin: String,
    title: String,
    /// The client certificate, in DER.
    leaf: Vec<u8>,
    /// The reference of the private key. macOS opens the key from it.
    #[cfg_attr(windows, allow(dead_code))]
    key_reference: String,
    /// The deployment colour, 0xRRGGBB, for the title bars.
    color: u32,
    entry: Url,
    probe: Option<(Url, HashMap<String, String>)>,
    sign_in: Option<SignInLink>,
    /// The server confirmed the identity, or no probe was necessary.
    verified: bool,
    shown: bool,
    /// The plugin closes the window. The window sends no "closed" event.
    closed: bool,
    ready: Option<mpsc::Sender<Answer<()>>>,
}

impl Flow {
    fn permits(&self, url: &Url) -> bool {
        is_deployment_url(self.origin.clone(), url.to_string())
    }

    fn finish(&mut self, answer: Answer<()>) {
        if let Some(ready) = self.ready.take() {
            let _ = ready.send(answer);
        }
    }
}

type Shared = Arc<Mutex<Flow>>;

/// The open deployment window, if there is one.
#[derive(Default)]
pub struct Browser(Mutex<Option<Shared>>);

fn identity_failed() -> PluginError {
    PluginError::new(
        "IdentityFailed",
        "The deployment did not confirm the identity of this device.",
    )
}

/// The browser closed before the first deployment page, as on Android and iOS.
fn closed() -> PluginError {
    PluginError::new("Closed", "The deployment browser closed.")
}

fn invalid_url() -> PluginError {
    PluginError::new("InvalidUrl", "The URL is not inside the deployment domain.")
}

fn label(deployment: &Deployment) -> String {
    if deployment.name.is_empty() {
        Url::parse(&deployment.origin)
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned))
            .unwrap_or_else(|| deployment.origin.clone())
    } else {
        deployment.name.clone()
    }
}

/// The website data folder of a deployment.
#[cfg(not(target_os = "macos"))]
pub fn data_directory(store: &Store, id: &str) -> PathBuf {
    store.web.join(id)
}

/// The website data store of a deployment. WebKit names a store with a UUID,
/// and a deployment id is a UUID.
#[cfg(target_os = "macos")]
fn data_store(id: &str) -> Answer<[u8; 16]> {
    uuid::Uuid::parse_str(id)
        .map(uuid::Uuid::into_bytes)
        .map_err(|_| EnrollmentError::NativeFailure.into())
}

/// Remove the website data of a deployment.
#[cfg(target_os = "macos")]
pub fn remove_data(app: &AppHandle, id: &str) {
    let Ok(store) = data_store(id) else { return };
    let app = app.clone();
    // WebKit removes a data store only when its web views are gone.
    std::thread::spawn(move || {
        for _ in 0..20 {
            if tauri::async_runtime::block_on(app.remove_profile(store)).is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    });
}

/// The app menu item returns to the deployment list. Call this one time.
#[cfg(target_os = "macos")]
pub fn listen_to_menu(app: &AppHandle) {
    app.on_menu_event(|app, event| {
        if event.id() == DEPLOYMENTS_ITEM
            && let Some(store) = app.try_state::<Arc<Store>>()
        {
            let flow = store.browser.0.lock().ok().and_then(|open| open.clone());
            if let Some(flow) = flow {
                shut(app, &flow, Some("deployments"), closed());
            }
        }
    });
}

/// Open the deployment window. Return when the first deployment page is visible.
pub fn open(
    app: &AppHandle,
    store: &Store,
    deployment: Deployment,
    entry: String,
    probe: Option<Probe>,
    sign_in: Option<SignInLink>,
    bar_label: Option<String>,
) -> Answer<()> {
    let (leaf, key_reference, callsign) = {
        let _serial = store.serial()?;
        store
            .identity(&deployment.id)?
            .credentials()
            .ok()
            .and_then(|credentials| {
                let leaf = credentials.certificate_chain.into_iter().next()?;
                Some((leaf, credentials.key_reference, credentials.common_name))
            })
            .ok_or(EnrollmentError::KeyUnavailable)?
    };
    // The PIN prompt of a security key comes before the window, not in the
    // middle of a TLS handshake.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    crate::keys::unlock(&key_reference)?;
    // One device can hold an administrator and a user of the same deployment.
    let title = format!("{} · {callsign}", label(&deployment));
    let permits = |url: &str| is_deployment_url(deployment.origin.clone(), url.into());
    if !permits(&entry) || probe.as_ref().is_some_and(|probe| !permits(&probe.url)) {
        return Err(invalid_url());
    }
    let entry = Url::parse(&entry).map_err(|_| invalid_url())?;
    let probe = probe
        .map(|probe| Ok((Url::parse(&probe.url)?, probe.expect)))
        .transpose()
        .map_err(|_: url::ParseError| invalid_url())?;
    let first = probe.as_ref().map_or(&entry, |(url, _)| url).clone();
    let domain = Url::parse(&deployment.origin)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .ok_or_else(invalid_url)?;

    close(app, store);
    // The old window closes on the event loop. The new window needs its label.
    for _ in 0..50 {
        if app.get_webview_window(WINDOW).is_none() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let (ready, answer) = mpsc::channel();
    let flow = Arc::new(Mutex::new(Flow {
        id: deployment.id.clone(),
        origin: deployment.origin.clone(),
        title: title.clone(),
        leaf: leaf.clone(),
        key_reference: key_reference.clone(),
        color: deployment.color,
        entry,
        verified: probe.is_none(),
        probe,
        sign_in,
        shown: false,
        closed: false,
        ready: Some(ready),
    }));
    // A removed security key ends the session: forget the PIN, delete the web
    // session of the deployment and close its windows.
    #[cfg(unix)]
    if let Some(slot) = crate::keys::piv_slot(&key_reference) {
        let (app, flow) = (app.clone(), flow.clone());
        std::thread::spawn(move || {
            // On macOS the app signs on the card in this process, and a check
            // missed the card one time while the card was in use.
            let limit = if cfg!(target_os = "macos") { 2 } else { 1 };
            let mut missed = 0;
            while flow.lock().is_ok_and(|flow| !flow.closed) {
                missed = if crate::piv::present(&slot) {
                    0
                } else {
                    missed + 1
                };
                if missed == limit {
                    crate::piv::forget();
                    // shortcut: on macOS the web session stays in the data store, clear it when the server sessions outlive the TLS connection.
                    #[cfg(target_os = "linux")]
                    for (label, window) in app.webview_windows() {
                        if label == WINDOW || label.starts_with(POPUP) {
                            let _ = window.with_webview(|webview| {
                                crate::webview::clear_session(&webview.inner())
                            });
                        }
                    }
                    shut(&app, &flow, Some("keyRemoved"), closed());
                    break;
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        });
    }
    // A failure from here on must close the window, the card check and the menu.
    let shown = (|| -> Answer<()> {
        *store
            .browser
            .0
            .lock()
            .map_err(|_| EnrollmentError::NativeFailure)? = Some(flow.clone());

        let native = |_| PluginError::from(EnrollmentError::NativeFailure);
        let main = app
            .get_webview_window(MAIN_WINDOW)
            .ok_or(EnrollmentError::NativeFailure)?;
        let scale = main.scale_factor().map_err(native)?;
        let size: LogicalSize<f64> = main.inner_size().map_err(native)?.to_logical(scale);
        let position: LogicalPosition<f64> =
            main.outer_position().map_err(native)?.to_logical(scale);
        let maximized = main.is_maximized().unwrap_or(false);
        let back = MenuItem::with_id(
            app,
            DEPLOYMENTS_ITEM,
            format!("← {}", bar_label.as_deref().unwrap_or("Deployments")),
            true,
            // Windows shows the accelerator text inside a menu bar item, and the
            // accelerator does not work there. Alt and Enter reach the item.
            cfg!(target_os = "macos").then_some("CmdOrCtrl+Shift+D"),
        )
        .map_err(native)?;
        #[cfg(not(target_os = "macos"))]
        let menu = Menu::with_items(app, &[&back]).map_err(native)?;
        // macOS has one menu bar for the app. The item goes in a menu of its own
        // after the default menus, which have the copy and paste commands.
        #[cfg(target_os = "macos")]
        {
            let title = bar_label.as_deref().unwrap_or("Deployments");
            let menu = Menu::default(app).map_err(native)?;
            let deployments =
                tauri::menu::Submenu::with_items(app, title, true, &[&back]).map_err(native)?;
            menu.append(&deployments).map_err(native)?;
            app.set_menu(menu).map_err(native)?;
        }

        let builder = WebviewWindowBuilder::new(
            app,
            WINDOW,
            WebviewUrl::External(
                "about:blank"
                    .parse()
                    .map_err(|_| EnrollmentError::NativeFailure)?,
            ),
        )
        .title(title)
        .background_color(crate::BACKGROUND)
        .inner_size(size.width, size.height)
        .position(position.x, position.y)
        .min_inner_size(800.0, 600.0)
        .maximized(maximized)
        .visible(false);
        #[cfg(not(target_os = "macos"))]
        let builder = builder
            .menu(menu)
            .on_menu_event({
                let (app, flow) = (app.clone(), flow.clone());
                move |_, event| {
                    if event.id() == DEPLOYMENTS_ITEM {
                        shut(&app, &flow, Some("deployments"), closed());
                    }
                }
            })
            .data_directory(data_directory(store, &deployment.id));
        #[cfg(target_os = "macos")]
        let builder = builder
            .profile_identifier(data_store(&deployment.id)?)
            .user_agent(USER_AGENT);
        let window = builder
            .on_navigation({
                let (app, flow) = (app.clone(), flow.clone());
                move |url| navigation(&app, &flow, url)
            })
            .on_new_window({
                let (app, flow) = (app.clone(), flow.clone());
                move |url, features| new_window(&app, &flow, url, features)
            })
            .on_page_load({
                let (app, flow) = (app.clone(), flow.clone());
                move |window, payload| {
                    if payload.event() == PageLoadEvent::Finished {
                        page_loaded(&app, &flow, &window, payload.url().clone());
                    }
                }
            })
            .build()
            .map_err(native)?;
        crate::caption::paint(&window, deployment.color);

        window.on_window_event({
            let (app, flow) = (app.clone(), flow.clone());
            move |event| {
                // The user closed the window: open the deployment list.
                if let WindowEvent::Destroyed = event {
                    shut(&app, &flow, Some("deployments"), closed());
                }
            }
        });
        window
            .with_webview({
                let origin = deployment.origin.clone();
                move |webview| {
                    // Without the handler, WebView2 asks the user to pick a certificate.
                    #[cfg(windows)]
                    let _ = unsafe { select_certificate(&webview, leaf, origin) };
                    // SAFETY: the web view of the new window is live.
                    #[cfg(target_os = "macos")]
                    let _ = unsafe {
                        crate::webview::attach(webview.inner(), origin, &leaf, &key_reference)
                    };
                    #[cfg(target_os = "linux")]
                    crate::webview::attach(&webview.inner(), origin, leaf, key_reference);
                }
            })
            .map_err(native)?;
        // This browser always has the certificate, so the deployment must not show its
        // sign-in handoff page here.
        #[cfg(unix)]
        {
            let (set, done) = mpsc::channel();
            window
                .with_webview(move |webview| {
                    // SAFETY: the web view of the new window is live.
                    #[cfg(target_os = "macos")]
                    unsafe {
                        crate::webview::skip_handoff(webview.inner(), &domain, set)
                    };
                    #[cfg(target_os = "linux")]
                    crate::webview::skip_handoff(&webview.inner(), &domain, set);
                })
                .map_err(native)?;
            // The first page can be a sign-in page, so the cookie must be there first.
            let _ = done.recv_timeout(Duration::from_secs(5));
        }
        #[cfg(windows)]
        window
            .set_cookie(
                Cookie::build(("od_skip_handoff", "1"))
                    .domain(domain)
                    .path("/")
                    .secure(true)
                    .same_site(SameSite::Lax)
                    .build(),
            )
            .map_err(native)?;
        window.navigate(first).map_err(native)?;
        Ok(())
    })();
    if let Err(error) = shown {
        shut(app, &flow, None, closed());
        return Err(error);
    }

    match answer.recv_timeout(Duration::from_secs(120)) {
        Ok(answer) => answer,
        Err(_) => {
            close(app, store);
            Err(PluginError::new(
                "NetworkError",
                "The deployment did not answer.",
            ))
        }
    }
}

/// Close the deployment window. This sends no "closed" event.
pub fn close(app: &AppHandle, store: &Store) {
    let flow = store
        .browser
        .0
        .lock()
        .ok()
        .and_then(|mut current| current.take());
    if let Some(flow) = flow {
        shut(app, &flow, None, closed());
    }
}

/// Close the window if it shows this deployment.
pub fn close_for(app: &AppHandle, store: &Store, id: &str) {
    let open = store.browser.0.lock().ok().and_then(|current| {
        current
            .as_ref()
            .and_then(|flow| Some(flow.lock().ok()?.id == id))
    });
    if open == Some(true) {
        close(app, store);
    }
}

/// Mark the flow closed, show the main window and destroy the deployment window.
/// With a reason, tell the web UI. A waiting `open` gets the error.
fn shut(app: &AppHandle, flow: &Shared, reason: Option<&str>, error: PluginError) {
    let id = {
        let Ok(mut flow) = flow.lock() else { return };
        if flow.closed {
            return;
        }
        flow.closed = true;
        flow.finish(Err(error));
        flow.id.clone()
    };
    if let Some(store) = app.try_state::<Arc<Store>>()
        && let Ok(mut current) = store.browser.0.lock()
        && current.as_ref().is_some_and(|open| Arc::ptr_eq(open, flow))
    {
        *current = None;
    }
    // The app menu has no item for the deployment list again.
    #[cfg(target_os = "macos")]
    if let Ok(menu) = Menu::default(app) {
        let _ = app.set_menu(menu);
    }
    // The main window shows the deployment list again.
    if let Some(main) = app.get_webview_window(MAIN_WINDOW) {
        crate::caption::reset(&main);
        let _ = main.show();
        let _ = main.set_focus();
    }
    if let Some(reason) = reason {
        let _ = app.emit_to(
            MAIN_WINDOW,
            CLOSED_EVENT,
            json!({ "id": id, "reason": reason }),
        );
    }
    // The window may be inside one of its own callbacks. Destroy it after them.
    let app = app.clone();
    std::thread::spawn(move || {
        for (label, window) in app.webview_windows() {
            if label == WINDOW || label.starts_with(POPUP) {
                let _ = window.destroy();
            }
        }
    });
}

fn navigation(app: &AppHandle, flow: &Shared, url: &Url) -> bool {
    if url.as_str() == "about:blank" {
        return true;
    }
    let Ok(state) = flow.lock() else {
        return false;
    };
    if state.closed {
        return false;
    }
    if let Some(link) = &state.sign_in {
        // Stop at the client's redirect URI or where the sign-in leaves the deployment.
        let leaves = url.as_str().starts_with(&link.redirect_uri) || !state.permits(url);
        if leaves {
            drop(state);
            open_external(url);
            shut(app, flow, Some("signInEnd"), closed());
        }
        return !leaves;
    }
    let probe = state.probe.as_ref().is_some_and(|(probe, _)| probe == url);
    if state.permits(url) && (state.verified || probe) {
        return true;
    }
    if state.verified {
        // Web links and app links such as tak:// open in the default app.
        drop(state);
        open_external(url);
    } else {
        drop(state);
        shut(app, flow, None, identity_failed());
    }
    false
}

/// `window.open` and `target="_blank"`. A deployment page opens in a new window
/// with the certificate and the website data of the deployment, and with
/// `window.opener`. Other pages open in the default browser or app.
fn new_window(
    app: &AppHandle,
    flow: &Shared,
    url: Url,
    features: NewWindowFeatures,
) -> NewWindowResponse<tauri::Wry> {
    #[cfg_attr(windows, allow(unused_variables))]
    let (title, leaf, origin, color, key_reference) = {
        let Ok(state) = flow.lock() else {
            return NewWindowResponse::Deny;
        };
        if state.closed || !state.verified {
            return NewWindowResponse::Deny;
        }
        if !state.permits(&url) || state.sign_in.is_some() {
            drop(state);
            open_external(&url);
            return NewWindowResponse::Deny;
        }
        (
            state.title.clone(),
            state.leaf.clone(),
            state.origin.clone(),
            state.color,
            state.key_reference.clone(),
        )
    };
    let label = format!("{POPUP}{}", POPUPS.fetch_add(1, Ordering::Relaxed));
    // The popup uses the WebView2 environment of its opener, so it has the same
    // website data. WebView2 loads the URL itself.
    // WebKitGTK also loads the request into the related view that it gets back.
    // A second load from the builder races with it: the first load is cancelled,
    // and `location.reload()` in the popup ends on about:blank.
    #[cfg(target_os = "linux")]
    let url = Url::parse("about:blank").unwrap_or(url);
    let mut builder = WebviewWindowBuilder::new(app, label, WebviewUrl::External(url))
        .title(title)
        .background_color(crate::BACKGROUND);
    // A link with no size (`target="_blank"`) gets the size of the deployment window.
    let size = app.get_webview_window(WINDOW).and_then(|opener| {
        let scale = opener.scale_factor().ok()?;
        Some(opener.inner_size().ok()?.to_logical::<f64>(scale))
    });
    if let Some(size) = size {
        builder = builder.inner_size(size.width, size.height);
    }
    let builder = builder.window_features(features);
    // The window background has the deployment colour for the title bar. Show
    // the popup after its web view has the dark background, or that colour
    // flashes in the window before the first paint.
    #[cfg(target_os = "macos")]
    let builder = builder.user_agent(USER_AGENT).visible(false);
    let window = builder
        .on_navigation({
            let (app, flow) = (app.clone(), flow.clone());
            move |url| navigation(&app, &flow, url)
        })
        .on_new_window({
            let (app, flow) = (app.clone(), flow.clone());
            move |url, features| new_window(&app, &flow, url, features)
        })
        .build();
    let Ok(window) = window else {
        return NewWindowResponse::Deny;
    };
    crate::caption::paint(&window, color);
    #[cfg(target_os = "macos")]
    let shown = window.clone();
    let certificate = window.with_webview(move |webview| {
        #[cfg(windows)]
        let _ = unsafe { select_certificate(&webview, leaf, origin) };
        // SAFETY: the web view of the new window is live.
        #[cfg(target_os = "macos")]
        {
            let _ =
                unsafe { crate::webview::attach(webview.inner(), origin, &leaf, &key_reference) };
            let _ = shown.show();
        }
        #[cfg(target_os = "linux")]
        crate::webview::attach(&webview.inner(), origin, leaf, key_reference);
    });
    if certificate.is_err() {
        let _ = window.destroy();
        return NewWindowResponse::Deny;
    }
    NewWindowResponse::Create { window }
}

fn page_loaded(app: &AppHandle, flow: &Shared, window: &WebviewWindow, url: Url) {
    let Ok(mut state) = flow.lock() else { return };
    if state.closed {
        return;
    }
    if !state.verified {
        let Some((probe, expect)) = state.probe.clone() else {
            return;
        };
        if probe != url {
            return;
        }
        drop(state);
        read_probe(app, flow, window, expect);
        return;
    }
    let probe = state.probe.as_ref().is_some_and(|(probe, _)| *probe == url);
    if !state.shown && !probe && state.permits(&url) {
        state.shown = true;
        state.finish(Ok(()));
        drop(state);
        let _ = window.show();
        let _ = window.set_focus();
        if let Some(main) = app.get_webview_window(MAIN_WINDOW) {
            let _ = main.hide();
        }
    }
}

/// Read the probe page text and compare it with the expected values.
#[cfg(unix)]
fn read_probe(
    app: &AppHandle,
    flow: &Shared,
    window: &WebviewWindow,
    expect: HashMap<String, String>,
) {
    let read = window.eval_with_callback("document.body?.innerText.slice(0, 4097) ?? ''", {
        let (app, flow, window) = (app.clone(), flow.clone(), window.clone());
        move |result| {
            // The result is the page text as a JSON string.
            let text = serde_json::from_str::<String>(&result).ok();
            let entry = match flow.lock() {
                Ok(mut state) if !state.closed => match text {
                    Some(text) if confirm_probe(expect.clone(), text.as_bytes().to_vec()) => {
                        state.verified = true;
                        Some(state.entry.clone())
                    }
                    _ => None,
                },
                _ => return,
            };
            match entry {
                Some(entry) => {
                    let _ = window.navigate(entry);
                }
                None => shut(&app, &flow, None, identity_failed()),
            }
        }
    });
    if read.is_err() {
        shut(app, flow, None, identity_failed());
    }
}

/// Read the probe page text and compare it with the expected values.
#[cfg(windows)]
fn read_probe(
    app: &AppHandle,
    flow: &Shared,
    window: &WebviewWindow,
    expect: HashMap<String, String>,
) {
    let failed = (app.clone(), flow.clone());
    let (app, flow, window) = (app.clone(), flow.clone(), window.clone());
    let read = window.clone().with_webview(move |webview| {
        let handler = ExecuteScriptCompletedHandler::create(Box::new({
            let (app, flow) = (app.clone(), flow.clone());
            move |status, result| {
                let text = status
                    .ok()
                    .and_then(|()| serde_json::from_str::<String>(&result).ok());
                let entry = match flow.lock() {
                    Ok(mut state) if !state.closed => match text {
                        Some(text) if confirm_probe(expect.clone(), text.as_bytes().to_vec()) => {
                            state.verified = true;
                            Some(state.entry.clone())
                        }
                        _ => None,
                    },
                    _ => return Ok(()),
                };
                match entry {
                    Some(entry) => {
                        let _ = window.navigate(entry);
                    }
                    None => shut(&app, &flow, None, identity_failed()),
                }
                Ok(())
            }
        }));
        let started = unsafe {
            webview.controller().CoreWebView2().and_then(|core| {
                core.ExecuteScript(
                    &HSTRING::from("document.body?.innerText.slice(0, 4097) ?? ''"),
                    &handler,
                )
            })
        };
        if started.is_err() {
            shut(&app, &flow, None, identity_failed());
        }
    });
    if read.is_err() {
        shut(&failed.0, &failed.1, None, identity_failed());
    }
}

/// Give the deployment certificate to the deployment hosts, and no certificate to
/// other hosts.
#[cfg(windows)]
unsafe fn select_certificate(
    webview: &PlatformWebview,
    leaf: Vec<u8>,
    origin: String,
) -> windows_core::Result<()> {
    let core: ICoreWebView2_5 = unsafe { webview.controller().CoreWebView2()? }.cast()?;
    let handler = ClientCertificateRequestedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        unsafe {
            let mut host = PWSTR::null();
            args.Host(&mut host)?;
            let host = take_pwstr(host);
            let mut port = 0;
            args.Port(&mut port)?;
            // Services such as CryptPad have their own mTLS hosts and need the certificate too.
            if is_deployment_url(origin.clone(), format!("https://{host}:{port}/")) {
                let certificates = args.MutuallyTrustedCertificates()?;
                let mut count = 0;
                certificates.Count(&mut count)?;
                for index in 0..count {
                    let certificate = certificates.GetValueAtIndex(index)?;
                    let mut pem = PWSTR::null();
                    certificate.ToPemEncoding(&mut pem)?;
                    if pem_der(&take_pwstr(pem)).as_deref() == Some(leaf.as_slice()) {
                        args.SetSelectedCertificate(&certificate)?;
                        break;
                    }
                }
            }
            // With no selected certificate, the request continues without one.
            args.SetHandled(true)
        }
    }));
    let mut token = 0;
    unsafe { core.add_ClientCertificateRequested(&handler, &mut token) }
}

#[cfg(windows)]
fn pem_der(pem: &str) -> Option<Vec<u8>> {
    let body: String = pem
        .lines()
        .filter(|line| !line.starts_with("-----"))
        .collect();
    STANDARD.decode(body.trim()).ok()
}

/// Open a link outside the app with the default handler.
fn open_external(url: &Url) {
    if LOCAL_SCHEMES.contains(&url.scheme()) || url.scheme().starts_with("ms-") {
        return;
    }
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("/usr/bin/open")
        .arg(url.as_str())
        .spawn();
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("xdg-open")
        .arg(url.as_str())
        .spawn();
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
        let (verb, target) = (wide("open"), wide(url.as_str()));
        unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                target.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            );
        }
    }
}
