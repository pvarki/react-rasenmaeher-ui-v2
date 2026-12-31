//! The parts of a deployment window that need WebKit itself: the client
//! certificate and the cookie for all hosts of the deployment.
//!
//! WKWebView asks its navigation delegate for a client certificate. The
//! delegate of the web view library has no answer, so this module adds one to
//! the delegate class. The answer gives the deployment certificate to the
//! deployment hosts in the registered web views only. All other requests get
//! the default handling of the system.

use std::{
    cell::RefCell,
    collections::HashMap,
    ffi::{CStr, c_void},
    sync::{Once, mpsc},
};

use block2::{Block, RcBlock};
use enrollment_core::{EnrollmentError, is_deployment_url};
use objc2::{
    ffi::class_addMethod,
    msg_send,
    rc::Retained,
    runtime::{AnyObject, Imp, Sel},
    sel,
};
use objc2_foundation::{
    NSDictionary, NSHTTPCookie, NSHTTPCookieDomain, NSHTTPCookieName, NSHTTPCookiePath,
    NSHTTPCookieSecure, NSHTTPCookieValue, NSString, NSURLAuthenticationChallenge,
    NSURLAuthenticationMethodClientCertificate, NSURLCredential, ns_string,
};

use super::{enclave, keys};

/// `NSURLSessionAuthChallengeUseCredential`.
const USE_CREDENTIAL: isize = 0;
/// `NSURLSessionAuthChallengePerformDefaultHandling`.
const DEFAULT_HANDLING: isize = 1;
/// `NSURLCredentialPersistenceForSession`.
const FOR_SESSION: usize = 1;

struct Client {
    origin: String,
    credential: Retained<NSURLCredential>,
}

thread_local! {
    /// The web views that have a certificate, by address. Only the main thread
    /// uses the map. A closed web view stays in the map until a new web view
    /// with the same address replaces it: each deployment web view registers
    /// before its first request.
    static CLIENTS: RefCell<HashMap<usize, Client>> = RefCell::new(HashMap::new());
}

type Completion = Block<dyn Fn(isize, *mut NSURLCredential)>;

/// `webView:didReceiveAuthenticationChallenge:completionHandler:`.
unsafe extern "C-unwind" fn challenged(
    _delegate: &AnyObject,
    _selector: Sel,
    webview: &AnyObject,
    challenge: &NSURLAuthenticationChallenge,
    completion: &Completion,
) {
    let space = challenge.protectionSpace();
    // SAFETY: the static is a constant of the Foundation framework.
    let wants_certificate =
        &*space.authenticationMethod() == unsafe { NSURLAuthenticationMethodClientCertificate };
    let credential = CLIENTS.with_borrow(|clients| {
        let client = clients.get(&(std::ptr::from_ref(webview) as usize))?;
        // Services such as CryptPad have their own mTLS hosts and need the certificate too.
        let url = format!("https://{}:{}/", space.host(), space.port());
        (wants_certificate && is_deployment_url(client.origin.clone(), url))
            .then(|| client.credential.clone())
    });
    match credential {
        Some(credential) => {
            completion.call((USE_CREDENTIAL, Retained::as_ptr(&credential).cast_mut()))
        }
        None => completion.call((DEFAULT_HANDLING, std::ptr::null_mut())),
    }
}

/// Show [`crate::BACKGROUND`] in the web view until a page paints. Tauri sets
/// the web view background on Linux and Windows only. WebKit takes the colour
/// through `_setBackgroundColor:` (WebKit SPI on macOS), like WebKitGTK does
/// through its public call. The web view stays opaque, so the deployment colour
/// of the window behind it, which the title bar shows, does not show through.
///
/// # Safety
/// `webview` must be a live `WKWebView`, and this must run on the main thread.
pub unsafe fn draw_no_background(webview: *mut c_void) {
    let webview = webview.cast::<AnyObject>();
    let tauri::window::Color(red, green, blue, _) = crate::BACKGROUND;
    let [red, green, blue] = [red, green, blue].map(|c| f64::from(c) / 255.0);
    // An Objective-C exception must not go through the Rust code of the caller.
    let _ = objc2::exception::catch(std::panic::AssertUnwindSafe(|| unsafe {
        let responds: bool = msg_send![webview, respondsToSelector: sel!(_setBackgroundColor:)];
        if !responds {
            eprintln!("The web view has no background colour setting.");
            return;
        }
        let color: *mut AnyObject = msg_send![
            objc2::class!(NSColor),
            colorWithSRGBRed: red,
            green: green,
            blue: blue,
            alpha: 1.0f64
        ];
        let _: () = msg_send![webview, _setBackgroundColor: color];
    }));
}

/// Give the certificate to the deployment hosts in this web view. Call this on
/// the main thread before the web view loads a deployment page.
///
/// # Safety
/// `webview` must be a live `WKWebView`.
pub unsafe fn attach(
    webview: *mut c_void,
    origin: String,
    leaf: &[u8],
    key_reference: &str,
) -> Result<(), EnrollmentError> {
    // SAFETY: the caller gives a live web view on the main thread.
    unsafe { draw_no_background(webview) };
    let identity = enclave::identity(leaf, &*keys::open(key_reference, leaf)?)?;
    // An Objective-C exception must not go through the Rust code of the caller.
    objc2::exception::catch(std::panic::AssertUnwindSafe(|| unsafe {
        attach_identity(webview, origin, &identity)
    }))
    .map_err(|exception| {
        eprintln!("The web view did not take the certificate: {exception:?}");
        EnrollmentError::NativeFailure
    })?
}

unsafe fn attach_identity(
    webview: *mut c_void,
    origin: String,
    identity: &AnyObject,
) -> Result<(), EnrollmentError> {
    // SAFETY: the identity is a valid SecIdentity, and the selector exists.
    let credential: Retained<NSURLCredential> = unsafe {
        msg_send![
            objc2::class!(NSURLCredential),
            credentialWithIdentity: std::ptr::from_ref(identity),
            // The server has the issuing CA, so the leaf certificate is sufficient.
            certificates: std::ptr::null::<AnyObject>(),
            persistence: FOR_SESSION,
        ]
    };
    CLIENTS.with_borrow_mut(|clients| {
        clients.insert(webview as usize, Client { origin, credential });
    });

    // SAFETY: the caller gives a live WKWebView.
    let webview = unsafe { &*webview.cast::<AnyObject>() };
    let delegate: Option<Retained<AnyObject>> = unsafe { msg_send![webview, navigationDelegate] };
    let delegate = delegate.ok_or(EnrollmentError::NativeFailure)?;
    static ADDED: Once = Once::new();
    ADDED.call_once(|| {
        const TYPES: &CStr = c"v@:@@@?";
        // SAFETY: the function has the signature of the selector, as `TYPES` describes it.
        unsafe {
            let function: Imp = std::mem::transmute(challenged as *const ());
            class_addMethod(
                std::ptr::from_ref(delegate.class()).cast_mut(),
                sel!(webView:didReceiveAuthenticationChallenge:completionHandler:),
                function,
                TYPES.as_ptr(),
            );
        }
    });
    // WKWebView reads the methods of its delegate when the delegate is set.
    unsafe {
        let _: () = msg_send![webview, setNavigationDelegate: Option::<&AnyObject>::None];
        let _: () = msg_send![webview, setNavigationDelegate: &*delegate];
    }
    Ok(())
}

/// Set the cookie that stops the sign-in handoff page, for the deployment
/// domain and its subdomains. `done` gets a message when WebKit has the cookie.
/// The cookie call of the web view library removes the dot at the start of a
/// domain, and WebKit then gives the cookie to one host only.
///
/// # Safety
/// `webview` must be a live `WKWebView`. Call this on the main thread.
pub unsafe fn skip_handoff(webview: *mut c_void, domain: &str, done: mpsc::Sender<()>) {
    let domain = NSString::from_str(&format!(".{domain}"));
    let values: [&AnyObject; 5] = [
        ns_string!("od_skip_handoff"),
        ns_string!("1"),
        &domain,
        ns_string!("/"),
        ns_string!("TRUE"),
    ];
    // SAFETY: the statics are constants of the Foundation framework.
    let properties = unsafe {
        NSDictionary::<NSString, AnyObject>::from_slices(
            &[
                NSHTTPCookieName,
                NSHTTPCookieValue,
                NSHTTPCookieDomain,
                NSHTTPCookiePath,
                NSHTTPCookieSecure,
            ],
            &values,
        )
    };
    // SAFETY: the properties have the types that the cookie expects.
    let Some(cookie) = (unsafe { NSHTTPCookie::cookieWithProperties(&properties) }) else {
        return;
    };
    let finished = RcBlock::new(move || {
        let _ = done.send(());
    });
    let set = objc2::exception::catch(std::panic::AssertUnwindSafe(|| {
        // SAFETY: the caller gives a live WKWebView, and the selectors exist.
        unsafe {
            let webview = &*webview.cast::<AnyObject>();
            let configuration: Retained<AnyObject> = msg_send![webview, configuration];
            let store: Retained<AnyObject> = msg_send![&*configuration, websiteDataStore];
            let cookies: Retained<AnyObject> = msg_send![&*store, httpCookieStore];
            let _: () = msg_send![&*cookies, setCookie: &*cookie, completionHandler: &*finished];
        }
    }));
    if let Err(exception) = set {
        eprintln!("The web view did not take the cookie: {exception:?}");
    }
}
