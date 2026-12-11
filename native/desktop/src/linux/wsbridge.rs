//! WebSockets of the deployment windows, through the app.
//!
//! WebKitGTK sends no client certificate on a WebSocket, so the WebSocket of a
//! service behind mTLS, such as CryptPad, fails. `wsbridge.js` gives the WebSockets
//! to deployment hosts to the app, which opens them with libsoup and answers the
//! certificate request with the deployment certificate, as the window does for
//! its HTTPS requests. Only hosts of the deployment domain are allowed.
//!
//! A popup sends its script messages through the content manager of the window
//! that opened it. One bridge serves all windows of a deployment identity. Each
//! page sends a random key with its requests. The bridge asks the windows which
//! one has that key, and sends the events of the page's sockets to that window
//! only.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use enrollment_core::is_deployment_url;
use javascriptcore::ValueExt;
use serde::Deserialize;
use serde_json::{Value, json};
use soup::prelude::*;
use url::Url;
use webkit2gtk::{
    LoadEvent, SettingsExt, UserContentInjectedFrames, UserContentManagerExt, UserScript,
    UserScriptInjectionTime, WebView, WebViewExt, gio,
    glib::{self, translate::ToGlibPtr},
};

const HANDLER: &str = "odWebSocket";
const SCRIPT: &str = include_str!("wsbridge.js");
/// Marks a content manager that has the handler.
const DATA: &str = "opendefence-ws-bridge";
const TEXT: i32 = soup::ffi::SOUP_WEBSOCKET_DATA_TEXT;

#[derive(Deserialize)]
struct Message {
    page: String,
    #[serde(flatten)]
    request: Request,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
enum Request {
    Open {
        id: u32,
        url: String,
        #[serde(default)]
        protocols: Vec<String>,
    },
    Send {
        id: u32,
        text: Option<String>,
        binary: Option<String>,
    },
    Close {
        id: u32,
        code: u16,
        reason: String,
    },
}

/// The client certificate of the deployment, and the PIN of its key when the key
/// asks for one.
pub struct Credentials {
    pub certificate: Box<dyn Fn() -> Option<gio::TlsCertificate>>,
    pub pin: Box<dyn Fn() -> Option<String>>,
}

/// The sockets of one page.
struct Page {
    view: glib::WeakRef<WebView>,
    /// False when the page is gone. Late events of its sockets are dropped.
    alive: Rc<Cell<bool>>,
    open: HashMap<u32, soup::WebsocketConnection>,
    connecting: HashMap<u32, gio::Cancellable>,
}

struct Bridge {
    /// The key in `BRIDGES`.
    key: String,
    origin: String,
    session: soup::Session,
    credentials: Credentials,
    views: RefCell<Vec<glib::WeakRef<WebView>>>,
    pages: RefCell<HashMap<String, Page>>,
    /// Requests of pages whose window is not known yet.
    waiting: RefCell<HashMap<String, Vec<Request>>>,
}

thread_local! {
    /// The bridge of each deployment identity, by origin and key.
    static BRIDGES: RefCell<HashMap<String, Rc<Bridge>>> = RefCell::default();
}

/// Give the WebSockets of the deployment pages in this window to the app.
/// `identity` tells the identities of one deployment apart, for example an
/// administrator and a user; their windows use different certificates.
pub fn install(webview: &WebView, origin: String, identity: &str, credentials: Credentials) {
    let Some(domain) = Url::parse(&origin)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
    else {
        return;
    };
    let key = format!("{origin} {identity}");
    let bridge = BRIDGES.with_borrow_mut(|bridges| {
        bridges
            .entry(key.clone())
            .or_insert_with(|| {
                Rc::new(Bridge {
                    key,
                    origin,
                    session: soup::Session::new(),
                    credentials,
                    views: RefCell::default(),
                    pages: RefCell::default(),
                    waiting: RefCell::default(),
                })
            })
            .clone()
    });
    // A popup reports its own content manager, but WebKit sends its script
    // messages through the manager of the window that opened it. So every
    // manager gets the handler, and the bridge asks all its windows for a page.
    if let Some(manager) = webview.user_content_manager() {
        // SAFETY: only this function sets this key, and always to a bool.
        let wired = unsafe { manager.data::<bool>(DATA) }.is_some();
        if !wired && manager.register_script_message_handler(HANDLER) {
            let source = SCRIPT.replace("\"__DOMAIN__\"", &json!(domain).to_string());
            let allow = [
                format!("https://{domain}/*"),
                format!("https://*.{domain}/*"),
            ];
            let allow: Vec<&str> = allow.iter().map(String::as_str).collect();
            manager.add_script(&UserScript::new(
                &source,
                UserContentInjectedFrames::TopFrame,
                UserScriptInjectionTime::Start,
                &allow,
                &[],
            ));
            manager.connect_script_message_received(Some(HANDLER), {
                let bridge = Rc::downgrade(&bridge);
                move |_, result| {
                    let message = result
                        .js_value()
                        .map(|value| value.to_str())
                        .and_then(|text| serde_json::from_str::<Message>(&text).ok());
                    if let (Some(bridge), Some(message)) = (bridge.upgrade(), message) {
                        bridge.receive(message);
                    }
                }
            });
            // SAFETY: the value type matches the read above.
            unsafe { manager.set_data(DATA, true) };
        }
    }
    bridge.add_view(webview);
}

impl Bridge {
    fn add_view(self: &Rc<Self>, view: &WebView) {
        // WebKit keeps no page with a WebSocket in its back-forward cache, but it
        // cannot see the bridged sockets. A page restored from the cache would
        // keep sockets that the bridge closed at the navigation, and wait forever.
        if let Some(settings) = WebViewExt::settings(view) {
            settings.set_enable_page_cache(false);
        }
        self.views.borrow_mut().push(view.downgrade());
        // A new page has new sockets. Close the sockets of the old page.
        view.connect_load_changed({
            let bridge = Rc::downgrade(self);
            move |view, event| {
                if let (LoadEvent::Committed, Some(bridge)) = (event, bridge.upgrade()) {
                    bridge.close_pages(|page| page == Some(view.clone()));
                }
            }
        });
        view.add_weak_ref_notify_local({
            let bridge = Rc::downgrade(self);
            move || {
                if let Some(bridge) = bridge.upgrade() {
                    bridge
                        .views
                        .borrow_mut()
                        .retain(|view| view.upgrade().is_some());
                    bridge.close_pages(|page| page.is_none());
                    if bridge.views.borrow().is_empty() {
                        BRIDGES.with_borrow_mut(|bridges| bridges.remove(&bridge.key));
                    }
                }
            }
        });
    }

    fn close_pages(&self, gone: impl Fn(Option<WebView>) -> bool) {
        let closed: Vec<Page> = {
            let mut pages = self.pages.borrow_mut();
            let keys: Vec<String> = pages
                .iter()
                .filter(|(_, page)| gone(page.view.upgrade()))
                .map(|(key, _)| key.clone())
                .collect();
            keys.iter().filter_map(|key| pages.remove(key)).collect()
        };
        for page in closed {
            page.alive.set(false);
            for pending in page.connecting.into_values() {
                pending.cancel();
            }
            for socket in page.open.into_values() {
                socket.close(1001, None);
            }
        }
    }

    fn receive(self: &Rc<Self>, Message { page, request }: Message) {
        if self.pages.borrow().contains_key(&page) {
            return self.handle(&page, request);
        }
        let first = {
            let mut waiting = self.waiting.borrow_mut();
            let queue = waiting.entry(page.clone()).or_default();
            queue.push(request);
            queue.len() == 1
        };
        if first {
            self.find_view(page);
        }
    }

    /// Ask each window for its page key, and keep the window that has `page`.
    fn find_view(self: &Rc<Self>, page: String) {
        let views: Vec<WebView> = self
            .views
            .borrow()
            .iter()
            .filter_map(|view| view.upgrade())
            .collect();
        let remaining = Rc::new(Cell::new(views.len()));
        if views.is_empty() {
            self.waiting.borrow_mut().remove(&page);
        }
        for view in views {
            let bridge = self.clone();
            let (page, remaining, owner) = (page.clone(), remaining.clone(), view.downgrade());
            view.evaluate_javascript(
                "window.__odPage",
                None,
                None,
                None::<&gio::Cancellable>,
                move |result| {
                    remaining.set(remaining.get() - 1);
                    let found = result.is_ok_and(|key| key.is_string() && key.to_str() == page);
                    if found && !bridge.pages.borrow().contains_key(&page) {
                        bridge.pages.borrow_mut().insert(
                            page.clone(),
                            Page {
                                view: owner,
                                alive: Rc::new(Cell::new(true)),
                                open: HashMap::new(),
                                connecting: HashMap::new(),
                            },
                        );
                        let requests = bridge.waiting.borrow_mut().remove(&page);
                        for request in requests.unwrap_or_default() {
                            bridge.handle(&page, request);
                        }
                    } else if remaining.get() == 0
                        && let Some(dropped) = bridge.waiting.borrow_mut().remove(&page)
                    {
                        eprintln!(
                            "The WebSocket bridge found no window for a page. It dropped {} requests.",
                            dropped.len()
                        );
                    }
                },
            );
        }
    }

    fn handle(self: &Rc<Self>, page: &str, request: Request) {
        let socket = |id| {
            self.pages
                .borrow()
                .get(page)
                .and_then(|page| page.open.get(&id).cloned())
        };
        match request {
            Request::Open { id, url, protocols } => self.open(page, id, &url, protocols),
            Request::Send { id, text, binary } => {
                let Some(socket) = socket(id) else {
                    return;
                };
                if let Some(text) = text {
                    socket.send_text(&text);
                } else if let Some(bytes) = binary.and_then(|b| STANDARD.decode(b).ok()) {
                    // SAFETY: the connection is live and the slice outlives the call,
                    // which copies it. The binding has no safe call for this.
                    unsafe {
                        soup::ffi::soup_websocket_connection_send_binary(
                            socket.to_glib_none().0,
                            bytes.as_ptr().cast(),
                            bytes.len(),
                        );
                    }
                }
            }
            Request::Close { id, code, reason } => {
                if let Some(socket) = socket(id) {
                    socket.close(code, Some(&reason));
                } else if let Some(pending) = self
                    .pages
                    .borrow_mut()
                    .get_mut(page)
                    .and_then(|page| page.connecting.remove(&id))
                {
                    pending.cancel();
                }
            }
        }
    }

    /// The URL to open, if it is a WebSocket URL of the deployment.
    fn target(&self, url: &str) -> Option<Url> {
        let url = Url::parse(url).ok()?;
        if url.scheme() != "wss" {
            return None;
        }
        let mut https = url.clone();
        https.set_scheme("https").ok()?;
        is_deployment_url(self.origin.clone(), https.to_string()).then_some(url)
    }

    fn open(self: &Rc<Self>, page: &str, id: u32, url: &str, protocols: Vec<String>) {
        let (view, alive) = match self.pages.borrow().get(page) {
            Some(entry) => (entry.view.upgrade(), entry.alive.clone()),
            None => return,
        };
        let Some(message) = self
            .target(url)
            .and_then(|url| soup::Message::new("GET", url.as_str()).ok())
        else {
            self.deliver(page, id, json!({ "type": "error" }));
            self.deliver(page, id, json!({ "type": "close", "code": 1006 }));
            return;
        };
        message.connect_request_certificate({
            let bridge = self.clone();
            move |message, _| {
                message.set_tls_client_certificate((bridge.credentials.certificate)().as_ref());
                true
            }
        });
        message.connect_request_certificate_password({
            let bridge = self.clone();
            move |message, password| {
                let Some(pin) = (bridge.credentials.pin)() else {
                    return false;
                };
                // SAFETY: the password object is live and copies the value.
                unsafe {
                    gio::ffi::g_tls_password_set_value(
                        password.to_glib_none().0,
                        pin.as_ptr(),
                        pin.len() as isize,
                    );
                }
                message.tls_client_certificate_password_request_complete();
                true
            }
        });
        let origin = view
            .and_then(|view| view.uri())
            .and_then(|uri| Url::parse(&uri).ok())
            .map(|uri| uri.origin().ascii_serialization());
        let protocols: Vec<&str> = protocols.iter().map(String::as_str).collect();
        let cancellable = gio::Cancellable::new();
        if let Some(entry) = self.pages.borrow_mut().get_mut(page) {
            entry.connecting.insert(id, cancellable.clone());
        }
        let bridge = self.clone();
        let page = page.to_owned();
        self.session.websocket_connect_async(
            &message,
            origin.as_deref(),
            &protocols,
            glib::Priority::DEFAULT,
            Some(&cancellable),
            move |result| {
                if !alive.get() {
                    if let Ok(socket) = result {
                        socket.close(1001, None);
                    }
                    return;
                }
                if let Some(entry) = bridge.pages.borrow_mut().get_mut(&page) {
                    entry.connecting.remove(&id);
                }
                match result {
                    Ok(socket) => bridge.opened(page, alive, id, socket),
                    Err(_) => {
                        bridge.deliver(&page, id, json!({ "type": "error" }));
                        bridge.deliver(&page, id, json!({ "type": "close", "code": 1006 }));
                    }
                }
            },
        );
    }

    fn opened(
        self: &Rc<Self>,
        page: String,
        alive: Rc<Cell<bool>>,
        id: u32,
        socket: soup::WebsocketConnection,
    ) {
        // Browsers set no limit. libsoup's default of 128 KiB cuts CryptPad's
        // larger messages.
        socket.set_max_incoming_payload_size(0);
        // libsoup 3.6 added a limit for the whole message. Older versions have none.
        if socket.find_property("max-total-message-size").is_some() {
            socket.set_property("max-total-message-size", 0u64);
        }
        socket.connect_message({
            let (bridge, page, alive) = (Rc::downgrade(self), page.clone(), alive.clone());
            move |_, kind, bytes| {
                let Some(bridge) = bridge.upgrade().filter(|_| alive.get()) else {
                    return;
                };
                let event = if kind == TEXT {
                    json!({ "type": "message", "text": String::from_utf8_lossy(bytes) })
                } else {
                    json!({ "type": "message", "binary": STANDARD.encode(bytes) })
                };
                bridge.deliver(&page, id, event);
            }
        });
        socket.connect_error({
            let (bridge, page, alive) = (Rc::downgrade(self), page.clone(), alive.clone());
            move |_, _| {
                if let Some(bridge) = bridge.upgrade().filter(|_| alive.get()) {
                    bridge.deliver(&page, id, json!({ "type": "error" }));
                }
            }
        });
        socket.connect_closed({
            let (bridge, page, alive) = (Rc::downgrade(self), page.clone(), alive.clone());
            move |socket| {
                let Some(bridge) = bridge.upgrade().filter(|_| alive.get()) else {
                    return;
                };
                if let Some(entry) = bridge.pages.borrow_mut().get_mut(&page) {
                    entry.open.remove(&id);
                }
                let code = socket.close_code();
                bridge.deliver(
                    &page,
                    id,
                    json!({
                        "type": "close",
                        "code": if code == 0 { 1005 } else { code },
                        "reason": socket.close_data().unwrap_or_default().as_str(),
                        "clean": code != 0 && code != 1006,
                    }),
                );
            }
        });
        let protocol = socket.protocol().unwrap_or_default().to_string();
        if let Some(entry) = self.pages.borrow_mut().get_mut(&page) {
            entry.open.insert(id, socket);
        }
        self.deliver(&page, id, json!({ "type": "open", "protocol": protocol }));
    }

    /// Send an event of a socket to the window of its page.
    fn deliver(&self, page: &str, id: u32, event: Value) {
        let Some(view) = self
            .pages
            .borrow()
            .get(page)
            .and_then(|entry| entry.view.upgrade())
        else {
            return;
        };
        let key = json!(page);
        view.evaluate_javascript(
            &format!("window.__odWebSocket && window.__odWebSocket({key}, {id}, {event})"),
            None,
            None,
            None::<&gio::Cancellable>,
            |_| {},
        );
    }
}
