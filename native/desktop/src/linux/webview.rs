//! The client certificate and the handoff cookie of the deployment windows, through
//! WebKitGTK.

use std::sync::mpsc;

use enrollment_core::{EnrollmentError, is_deployment_url};
use webkit2gtk::{
    AuthenticationRequest, AuthenticationRequestExt, AuthenticationScheme, CookieManagerExt,
    Credential, CredentialPersistence, PermissionRequestExt, SettingsExt,
    UserMediaPermissionRequest, UserMediaPermissionRequestExt, WebView, WebViewExt,
    WebsiteDataManagerExt, WebsiteDataManagerExtManual, WebsiteDataTypes,
    gio::{self, prelude::*},
    glib::{self, translate::ToGlibPtr},
};

use crate::{
    keys::{self, Key},
    piv,
};

/// The certificate with its private key, as the WebKit network process takes it.
fn certificate(leaf: &[u8], key_reference: &str) -> Result<gio::TlsCertificate, EnrollmentError> {
    let builder = gio::Initable::builder_with_type(gio::TlsBackend::default().certificate_type())
        .property("certificate", glib::ByteArray::from(leaf));
    let builder = match keys::open(key_reference)? {
        Key::Uri(uri) => builder.property("private-key-pkcs11-uri", uri),
        Key::Pkcs8(der) => builder.property("private-key", glib::ByteArray::from(&der[..])),
    };
    builder
        .build(None::<&gio::Cancellable>)
        .ok()
        .and_then(|object| object.downcast().ok())
        .ok_or(EnrollmentError::KeyUnavailable)
}

/// Answer a request. With no credential, the request continues without one.
fn answer(request: &AuthenticationRequest, credential: &Credential) {
    // SAFETY: both objects are live. The binding has no safe call for this.
    unsafe {
        webkit2gtk::ffi::webkit_authentication_request_authenticate(
            request.to_glib_none().0,
            credential.to_glib_none().0,
        );
    }
}

/// Give the deployment certificate to the deployment hosts, and no certificate to
/// other hosts.
pub fn attach(webview: &WebView, origin: String, leaf: Vec<u8>, key_reference: String) {
    // The approval page scans a QR code. Give the camera to deployment pages only.
    if let Some(settings) = WebViewExt::settings(webview) {
        settings.set_enable_media_stream(true);
    }
    // WebKitGTK sends no certificate on a WebSocket. The app opens them instead.
    crate::wsbridge::install(
        webview,
        origin.clone(),
        &key_reference,
        crate::wsbridge::Credentials {
            certificate: Box::new({
                let (leaf, key_reference) = (leaf.clone(), key_reference.clone());
                move || certificate(&leaf, &key_reference).ok()
            }),
            pin: Box::new({
                let key_reference = key_reference.clone();
                move || {
                    keys::piv_slot(&key_reference)
                        .and_then(|slot| piv::try_with(|card| card.checked_pin(&slot)).ok())
                }
            }),
        },
    );
    let camera_origin = origin.clone();
    webview.connect_permission_request(move |view, request| {
        let Some(media) = request.downcast_ref::<UserMediaPermissionRequest>() else {
            return false;
        };
        let page = view.uri().map(|uri| uri.to_string()).unwrap_or_default();
        if media.is_for_video_device()
            && !media.is_for_audio_device()
            && is_deployment_url(camera_origin.clone(), page)
        {
            request.allow();
        } else {
            request.deny();
        }
        true
    });
    webview.connect_authenticate(move |_, request| {
        let deployment = || {
            let host = request.host().unwrap_or_default();
            // Services such as CryptPad have their own mTLS hosts and need the certificate too.
            is_deployment_url(
                origin.clone(),
                format!("https://{host}:{}/", request.port()),
            )
        };
        match request.scheme() {
            AuthenticationScheme::ClientCertificateRequested => {
                let certificate = deployment()
                    .then(|| certificate(&leaf, &key_reference).ok())
                    .flatten();
                answer(
                    request,
                    &Credential::for_certificate(certificate.as_ref(), CredentialPersistence::None),
                );
                true
            }
            // A TPM key URI has the PIN. A security key asks the user for it.
            AuthenticationScheme::ClientCertificatePinRequested => {
                let pin = keys::piv_slot(&key_reference)
                    .filter(|_| deployment())
                    .and_then(|slot| piv::try_with(|card| card.checked_pin(&slot)).ok());
                match pin {
                    Some(pin) => answer(
                        request,
                        &Credential::for_certificate_pin(&pin, CredentialPersistence::None),
                    ),
                    None => request.cancel(),
                }
                true
            }
            _ => false,
        }
    });
}

/// Set the cookie that tells the deployment to show no sign-in handoff page, for
/// all hosts of the domain. Tauri's cookie call drops the dot at the start of
/// the domain, so the cookie would reach one host only.
/// Delete the cookies and session storage of the deployment, so its sites and
/// Keycloak forget the sign-in. The windows of one deployment share this data.
/// Local storage stays: it keeps settings such as the finished tutorials, and
/// the services that it serves need the key again.
pub fn clear_session(webview: &WebView) {
    if let Some(manager) = webview.website_data_manager() {
        manager.clear(
            WebsiteDataTypes::COOKIES | WebsiteDataTypes::SESSION_STORAGE,
            glib::TimeSpan(0),
            None::<&gio::Cancellable>,
            |_| {},
        );
    }
}

pub fn skip_handoff(webview: &WebView, domain: &str, done: mpsc::Sender<()>) {
    let Some(cookies) = webview
        .website_data_manager()
        .and_then(|manager| manager.cookie_manager())
    else {
        return;
    };
    let mut cookie = soup::Cookie::new("od_skip_handoff", "1", &format!(".{domain}"), "/", -1);
    cookie.set_secure(true);
    cookie.set_same_site_policy(soup::SameSitePolicy::Lax);
    cookies.add_cookie(&mut cookie, None::<&gio::Cancellable>, move |_| {
        let _ = done.send(());
    });
}
