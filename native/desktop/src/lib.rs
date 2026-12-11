//! The plugins of `@opendefence/native` for the Tauri desktop shell.
//!
//! The shell loads the web UI bundle in the `main` window with
//! [`INIT_SCRIPT`]. The script names the Capacitor platform "desktop", so the
//! bundle runs in app mode, and it sends cross-origin requests through
//! [`http_request`], as `CapacitorHttp` does on Android and iOS. The commands
//! answer the `main` window only: a deployment page gets no bridge.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use enrollment_core::{
    Deployment, EnrollmentError, Identity, IdentityPhase, IdentityStatus, KeyAlgorithm,
    KeySecurity, ProfileCatalog, SignInLink, parse_enrollment_input, parse_sign_in_link,
};
use serde::Serialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager, Webview};

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
compile_error!("The desktop plugins support Windows, macOS and Linux only.");

mod browser;
#[cfg_attr(target_os = "macos", path = "mac/caption.rs")]
#[cfg_attr(target_os = "linux", path = "linux/caption.rs")]
mod caption;
#[cfg(target_os = "macos")]
#[path = "mac/cardkey.rs"]
mod cardkey;
#[cfg(windows)]
mod certstore;
#[cfg(windows)]
mod chuid;
mod der;
#[cfg(target_os = "macos")]
#[path = "mac/enclave.rs"]
mod enclave;
#[cfg_attr(target_os = "macos", path = "mac/keys.rs")]
#[cfg_attr(target_os = "linux", path = "linux/keys.rs")]
mod keys;
mod p11;
#[cfg_attr(target_os = "macos", path = "mac/pin.rs")]
#[cfg_attr(target_os = "linux", path = "linux/pin.rs")]
mod pin;
mod piv;
mod scheme;
#[cfg_attr(target_os = "macos", path = "mac/state.rs")]
#[cfg_attr(target_os = "linux", path = "linux/state.rs")]
mod state;
#[cfg(target_os = "linux")]
#[path = "linux/tpm.rs"]
mod tpm;
#[cfg_attr(target_os = "macos", path = "mac/webview.rs")]
#[cfg_attr(target_os = "linux", path = "linux/webview.rs")]
#[cfg(unix)]
mod webview;
#[cfg(target_os = "linux")]
#[path = "linux/wsbridge.rs"]
mod wsbridge;
#[cfg(windows)]
mod yubico;

/// Sets the Capacitor platform and the fetch bridge in the bundle only.
pub const INIT_SCRIPT: &str = include_str!("init.js");

/// The label of the window that loads the bundle.
pub const MAIN_WINDOW: &str = "main";

/// The background of every window and web view before a page paints. Dark grey,
/// so that loading pages do not flash white in a dark room.
pub const BACKGROUND: tauri::window::Color = tauri::window::Color(0x20, 0x20, 0x20, 0xff);

/// Show [`BACKGROUND`] through the web view of a window until a page paints. On
/// Linux and Windows the window builder's background color does this already.
pub fn dark_web_view(window: &tauri::WebviewWindow) {
    #[cfg(target_os = "macos")]
    let _ = window.with_webview(|webview| {
        // SAFETY: Tauri runs this on the main thread with the live web view.
        unsafe { webview::draw_no_background(webview.inner()) }
    });
    #[cfg(not(target_os = "macos"))]
    let _ = window;
}

/// The main window gets this event when the app receives an `odenroll:` link.
const LINK_EVENT: &str = "sign-in-link";

#[cfg(windows)]
pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A rejected call. The web UI reads `code`, as from a Capacitor plugin.
#[derive(Debug, Serialize)]
pub struct PluginError {
    code: String,
    message: String,
}

impl PluginError {
    fn new(code: &str, message: &str) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

impl From<EnrollmentError> for PluginError {
    fn from(error: EnrollmentError) -> Self {
        Self::new(&format!("{error:?}"), &error.to_string())
    }
}

type Answer<T> = Result<T, PluginError>;

/// The saved state of the app, as `Store.kt` keeps it on Android.
pub struct Store {
    directory: PathBuf,
    /// One website data folder for each deployment. WebKit keeps the data itself.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    web: PathBuf,
    browser: browser::Browser,
    /// `odenroll:` links that the web UI has not taken yet.
    links: Mutex<Vec<String>>,
    /// One plugin call at a time uses the saved state, as on Android and iOS.
    /// The core rejects a second concurrent call with `Busy`.
    serial: Mutex<()>,
    catalog: ProfileCatalog,
    identities: Mutex<HashMap<String, Arc<Identity>>>,
    http: ureq::Agent,
}

impl Store {
    fn new(root: PathBuf) -> Answer<Self> {
        let directory = root.join("state");
        std::fs::create_dir_all(&directory)
            .map_err(|_| PluginError::from(EnrollmentError::StorageUnavailable))?;
        #[cfg(target_os = "linux")]
        tpm::configure(&directory);
        #[cfg(not(target_os = "linux"))]
        keys::configure(&directory);
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::NativeTls)
            .build();
        let http = ureq::Agent::config_builder()
            .tls_config(tls)
            // Redirects too: a redirect to plain HTTP would send the request in clear text.
            .https_only(true)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(60)))
            .build()
            .new_agent();
        Ok(Self {
            catalog: ProfileCatalog::new(Box::new(Self::file(&directory, "deployments"))),
            directory,
            web: root.join("web"),
            browser: browser::Browser::default(),
            links: Mutex::new(Vec::new()),
            serial: Mutex::new(()),
            identities: Mutex::new(HashMap::new()),
            http,
        })
    }

    fn file(directory: &std::path::Path, name: &str) -> state::ProtectedFile {
        state::ProtectedFile(directory.join(format!("{name}.bin")))
    }

    /// The plugins use only an id from the saved list for a key or a file name.
    fn deployment(&self, id: &str) -> Answer<Deployment> {
        self.catalog
            .current()?
            .deployments
            .into_iter()
            .find(|item| item.id == id)
            .ok_or_else(|| {
                PluginError::new(
                    "UnknownDeployment",
                    "The app does not know this deployment.",
                )
            })
    }

    fn key_name(id: &str) -> String {
        format!("opendefence-client-{id}")
    }

    fn identity(&self, id: &str) -> Answer<Arc<Identity>> {
        let id = self.deployment(id)?.id;
        let mut identities = self
            .identities
            .lock()
            .map_err(|_| PluginError::from(EnrollmentError::NativeFailure))?;
        Ok(identities
            .entry(id.clone())
            .or_insert_with(|| {
                Arc::new(Identity::new(
                    Box::new(Self::file(&self.directory, &format!("identity-{id}"))),
                    keys::provider(Self::key_name(&id)),
                ))
            })
            .clone())
    }

    fn session(&self, id: &str) -> Answer<state::ProtectedFile> {
        let id = self.deployment(id)?.id;
        Ok(Self::file(&self.directory, &format!("session-{id}")))
    }

    /// The entries of the deployment that a sign-in link belongs to. A device
    /// can have several.
    fn sign_in_targets(&self, link: String) -> Answer<(Vec<Deployment>, SignInLink)> {
        let deployments = self.catalog.current()?.deployments;
        let mut origins: Vec<String> = deployments.iter().map(|item| item.origin.clone()).collect();
        origins.sort();
        origins.dedup();
        let link = parse_sign_in_link(link, origins)?;
        let entries = deployments
            .into_iter()
            .filter(|item| item.origin == link.origin)
            .collect();
        Ok((entries, link))
    }

    fn remove(&self, app: &AppHandle, id: &str) -> Answer<()> {
        browser::close_for(app, self, id);
        use enrollment_core::StateStorage;
        let identity = self.identity(id)?;
        // Not `credentials`: it fails before approval and after expiry.
        let saved = identity.saved_key().ok().flatten();
        #[cfg(windows)]
        if let Some(leaf) = saved.as_ref().and_then(|saved| saved.leaf.as_deref()) {
            certstore::remove(leaf);
        }
        if let Some(saved) = &saved
            && let Some(slot) = keys::piv_slot(&saved.key_reference)
            && let Ok(held) = piv::with(|card| card.holds(&slot, &saved.spki))
        {
            // The saved key confirms the slot, so clear it here: the key provider
            // keeps a slot with a deployment certificate. Another key in the slot,
            // such as after another computer cleared it, stays.
            let file = self.directory.join(format!("{}.piv", Self::key_name(id)));
            if held && file.exists() {
                let _ = piv::with(|card| card.remove(&slot));
            }
            if let Err(error) = std::fs::remove_file(file)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                return Err(EnrollmentError::StorageUnavailable.into());
            }
        }
        identity.remove()?;
        self.session(id)?.remove()?;
        self.catalog.remove(id.into())?;
        if let Ok(mut identities) = self.identities.lock() {
            identities.remove(id);
        }
        // The web view may still hold the files for a moment after the window closes.
        #[cfg(not(target_os = "macos"))]
        {
            let web = browser::data_directory(self, id);
            std::thread::spawn(move || {
                for _ in 0..20 {
                    if !web.exists() || std::fs::remove_dir_all(&web).is_ok() {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(500));
                }
            });
        }
        #[cfg(target_os = "macos")]
        browser::remove_data(app, id);
        Ok(())
    }
}

/// Create the store in the local app data folder. Call this in the shell setup.
pub fn manage(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let store = Store::new(app.path().app_local_data_dir()?).map_err(|error| error.message)?;
    app.manage(Arc::new(store));
    #[cfg(target_os = "macos")]
    browser::listen_to_menu(app.handle());
    Ok(())
}

/// Register the `odenroll:` link scheme for the current user. Call this in the
/// shell setup. A failure leaves the app usable without sign-in links.
pub fn register_link_scheme() {
    if let Err(status) = scheme::register() {
        eprintln!("The app could not register the odenroll: links: error {status}.");
    }
}

/// Give the `odenroll:` links in the command line to the web UI, and show the
/// app. Call this with the arguments of each start of the program.
pub fn receive_links(app: &AppHandle, args: impl IntoIterator<Item = String>) {
    let links = scheme::links(args);
    if !links.is_empty()
        && let Some(store) = app.try_state::<Arc<Store>>()
        && let Ok(mut queue) = store.links.lock()
    {
        queue.extend(links);
        let _ = app.emit_to(MAIN_WINDOW, LINK_EVENT, ());
    }
    // Bring the visible window to the front: the deployment window, or the main window.
    let window = app
        .get_webview_window(browser::WINDOW)
        .filter(|window| window.is_visible().unwrap_or(false))
        .or_else(|| app.get_webview_window(MAIN_WINDOW));
    if let Some(window) = window {
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// Reject a call from any web view except the bundle window.
fn guard(webview: &Webview) -> Answer<()> {
    if webview.label() == MAIN_WINDOW {
        Ok(())
    } else {
        Err(PluginError::new(
            "NativeFailure",
            "This page cannot use the app plugins.",
        ))
    }
}

impl Store {
    /// Wait until no other plugin call uses the saved state.
    fn serial(&self) -> Answer<std::sync::MutexGuard<'_, ()>> {
        self.serial
            .lock()
            .map_err(|_| EnrollmentError::NativeFailure.into())
    }
}

/// Run the work off the main thread, one call at a time. A key operation can
/// take seconds.
async fn run<T: Send + 'static>(
    webview: Webview,
    store: &Arc<Store>,
    work: impl FnOnce(&Store) -> Answer<T> + Send + 'static,
) -> Answer<T> {
    run_parallel(webview, store, move |store| {
        let _serial = store.serial()?;
        work(store)
    })
    .await
}

/// Run work that waits for the network or the user off the main thread, next to
/// other calls. Lock `serial` for any part that reads the saved state.
async fn run_parallel<T: Send + 'static>(
    webview: Webview,
    store: &Arc<Store>,
    work: impl FnOnce(&Store) -> Answer<T> + Send + 'static,
) -> Answer<T> {
    guard(&webview)?;
    let store = store.clone();
    tauri::async_runtime::spawn_blocking(move || work(&store))
        .await
        .map_err(|_| PluginError::from(EnrollmentError::NativeFailure))?
}

type StoreState<'a> = tauri::State<'a, Arc<Store>>;

fn status_json(status: &IdentityStatus) -> Value {
    let mut value = json!({
        "phase": match status.phase {
            IdentityPhase::None => "none",
            IdentityPhase::CsrReady => "csrReady",
            IdentityPhase::Ready => "ready",
        }
    });
    if let Some(name) = &status.common_name {
        value["commonName"] = json!(name);
    }
    if let Some(algorithm) = status.algorithm {
        value["algorithm"] = json!(match algorithm {
            KeyAlgorithm::Rsa4096 => "rsa4096",
            KeyAlgorithm::Rsa2048 => "rsa2048",
            KeyAlgorithm::EcdsaP384 => "ecdsaP384",
        });
    }
    if let Some(security) = status.key_security {
        value["keySecurity"] = json!(match security {
            KeySecurity::SecureEnclave => "secureEnclave",
            KeySecurity::StrongBox => "strongBox",
            KeySecurity::SecurityKey => "securityKey",
            KeySecurity::Tee => "tee",
            // The core rejects a key with unknown storage before it saves a status.
            KeySecurity::Software | KeySecurity::Unverified => "software",
        });
    }
    if let Some(not_after) = status.not_after {
        value["notAfter"] = json!(not_after);
    }
    if status.adopted {
        value["adopted"] = json!(true);
    }
    value
}

#[tauri::command(rename_all = "camelCase")]
async fn parse_invite(
    webview: Webview,
    store: StoreState<'_>,
    deployment: String,
    code: String,
) -> Answer<Value> {
    run(webview, &store, move |_| {
        let invite = parse_enrollment_input(deployment, code)?;
        Ok(json!({
            "origin": invite.bootstrap_origin,
            "code": invite.code,
            "guidesOff": invite.guides_off,
        }))
    })
    .await
}

#[tauri::command(rename_all = "camelCase")]
async fn list_deployments(webview: Webview, store: StoreState<'_>) -> Answer<Value> {
    run(webview, &store, |store| {
        let list = store.catalog.current()?;
        let mut value = json!({ "deployments": list.deployments });
        if let Some(selected) = list.selected {
            value["selected"] = json!(selected);
        }
        Ok(value)
    })
    .await
}

#[tauri::command(rename_all = "camelCase")]
async fn add_deployment(
    webview: Webview,
    store: StoreState<'_>,
    origin: String,
) -> Answer<Deployment> {
    run(webview, &store, move |store| {
        let list = store
            .catalog
            .add(origin, uuid::Uuid::new_v4().to_string())?;
        list.deployments
            .into_iter()
            .find(|item| Some(&item.id) == list.selected.as_ref())
            .ok_or_else(|| EnrollmentError::NativeFailure.into())
    })
    .await
}

#[tauri::command(rename_all = "camelCase")]
async fn rename_deployment(
    webview: Webview,
    store: StoreState<'_>,
    id: String,
    name: String,
) -> Answer<()> {
    run(webview, &store, move |store| {
        store.catalog.rename(id, name)?;
        Ok(())
    })
    .await
}

#[tauri::command(rename_all = "camelCase")]
async fn select_deployment(
    webview: Webview,
    store: StoreState<'_>,
    id: Option<String>,
) -> Answer<()> {
    run(webview, &store, move |store| {
        store.catalog.select(id)?;
        Ok(())
    })
    .await
}

#[tauri::command(rename_all = "camelCase")]
async fn remove_deployment(webview: Webview, store: StoreState<'_>, id: String) -> Answer<()> {
    let app = webview.app_handle().clone();
    run(webview, &store, move |store| store.remove(&app, &id)).await
}

#[tauri::command(rename_all = "camelCase")]
async fn prepare_csr(
    webview: Webview,
    store: StoreState<'_>,
    id: String,
    common_name: String,
    root_pem: String,
) -> Answer<Value> {
    run(webview, &store, move |store| {
        let prepared = store.identity(&id)?.prepare_csr(common_name, root_pem)?;
        let mut value = status_json(&prepared.status);
        value["csrPem"] = json!(prepared.csr_pem);
        Ok(value)
    })
    .await
}

#[tauri::command(rename_all = "camelCase")]
async fn install_chain(
    webview: Webview,
    store: StoreState<'_>,
    id: String,
    chain_pem: String,
) -> Answer<Value> {
    run(webview, &store, move |store| {
        let deployment = store.deployment(&id)?;
        let identity = store.identity(&id)?;
        let status = identity.install_chain(chain_pem)?;
        let credentials = identity.credentials()?;
        // A key on a security key gets the certificate in its slot, so the slot
        // shows its callsign and deployment even after this app loses its data.
        // On Windows, the smart card minidriver also finds the key by it.
        if let (Some(slot), Some(leaf)) = (
            keys::piv_slot(&credentials.key_reference),
            credentials.certificate_chain.first(),
        ) {
            let stored = piv::with(|card| card.store_certificate(&slot, leaf));
            #[cfg(windows)]
            stored?;
            #[cfg(not(windows))]
            let _ = stored;
        }
        #[cfg(windows)]
        install_certificate(deployment, &credentials)?;
        #[cfg(target_os = "linux")]
        let _ = deployment;
        // The app keeps the certificate in its state. Check that the key fits it.
        // The core checked that the certificate fits the key.
        #[cfg(target_os = "macos")]
        {
            let _ = deployment;
            let leaf = credentials
                .certificate_chain
                .first()
                .ok_or(EnrollmentError::InvalidCertificate)?;
            enclave::identity(leaf, &*keys::open(&credentials.key_reference, leaf)?)?;
        }
        Ok(status_json(&status))
    })
    .await
}

/// Add the certificate to the Personal store of the user and link it to its
/// key, so WebView2 can give it to the deployment.
#[cfg(windows)]
fn install_certificate(
    deployment: Deployment,
    credentials: &enrollment_core::Credentials,
) -> Answer<()> {
    let label = if deployment.name.is_empty() {
        deployment.origin.trim_start_matches("https://").to_owned()
    } else {
        deployment.name
    };
    let (container, provider) =
        keys::container(&Store::key_name(&deployment.id), &credentials.key_reference)?;
    certstore::install(
        &credentials.certificate_chain,
        &container,
        provider,
        &format!("OpenDefence {label} {}", credentials.common_name),
    )?;
    Ok(())
}

/// The common names of the subject and the issuer of a certificate. The
/// placeholder certificate of a PIV key generation names itself, and an
/// attestation names no deployment.
fn certificate_names(der: &[u8]) -> Option<(String, String)> {
    use x509_parser::prelude::FromDer;
    let (_, certificate) = x509_parser::certificate::X509Certificate::from_der(der).ok()?;
    let name = |name: &x509_parser::x509::X509Name| {
        name.iter_common_name()
            .next()
            .and_then(|common| common.as_str().ok())
            .map(str::to_owned)
    };
    let (subject, issuer) = (name(certificate.subject())?, name(certificate.issuer())?);
    // ykcs11 shows a slot with a key but no certificate with its attestation.
    (subject != issuer && issuer != "Yubico PIV Attestation").then_some((subject, issuer))
}

/// The security key slots of the deployments on this device, with the id of
/// each deployment. A slot counts also before approval and after expiry.
fn security_key_slots_in_use(store: &Store) -> Answer<Vec<(piv::Slot, String)>> {
    let mut slots = Vec::new();
    for deployment in store.catalog.current()?.deployments {
        if let Some(saved) = store.identity(&deployment.id)?.saved_key()?
            && let Some(slot) = keys::piv_slot(&saved.key_reference)
        {
            slots.push((slot, deployment.id));
        }
    }
    Ok(slots)
}

/// The plugged-in security key and its retired slots in use. Each slot tells
/// whether a deployment on this device uses it, and the callsign and the
/// issuer of its certificate.
#[tauri::command(rename_all = "camelCase")]
async fn security_key(webview: Webview, store: StoreState<'_>) -> Answer<Value> {
    run(webview, &store, |store| {
        #[cfg(windows)]
        if yubico::setup_needed() {
            return Ok(json!({ "present": false, "slots": [], "setupNeeded": true }));
        }
        if !piv::card_present() {
            piv::forget();
            return Ok(json!({ "present": false, "slots": [] }));
        }
        let in_use = security_key_slots_in_use(store)?;
        let (serial, used) = piv::with(|card| Ok((card.serial().to_owned(), card.used())))?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.as_millis());
        let slots: Vec<Value> = used
            .into_iter()
            .map(|(id, certificate)| {
                let owner = in_use
                    .iter()
                    .find(|(used, _)| used.serial == serial && used.id == id)
                    .map(|(_, deployment)| deployment);
                let mut slot = json!({ "slot": piv::slot_name(id), "inUse": owner.is_some() });
                if let Some(deployment) = owner {
                    slot["deployment"] = json!(deployment);
                }
                if let Some(der) = certificate.as_deref()
                    && let Some((callsign, issuer)) = certificate_names(der)
                {
                    slot["callsign"] = json!(callsign);
                    slot["issuer"] = json!(issuer);
                    slot["expired"] = json!(
                        enrollment_core::not_after_millis(der)
                            .is_some_and(|end| u128::from(end) < now)
                    );
                }
                slot
            })
            .collect();
        Ok(json!({ "present": true, "slots": slots }))
    })
    .await
}

/// Install the Yubico software that a plugged-in YubiKey needs, with one UAC
/// prompt. Windows only.
#[tauri::command(rename_all = "camelCase")]
async fn install_security_key_support(webview: Webview, store: StoreState<'_>) -> Answer<()> {
    #[cfg(windows)]
    let install = yubico::install;
    #[cfg(not(windows))]
    let install = || Err(EnrollmentError::HardwareUnavailable);
    run_parallel(webview, &store, move |_| Ok(install()?)).await
}

/// Give a deployment entry the key and the certificate in a slot of the
/// security key, as another device enrolled them. The app writes no slot file
/// for the key, so removing the entry leaves the key on the security key.
#[tauri::command(rename_all = "camelCase")]
async fn adopt_security_key_slot(
    webview: Webview,
    store: StoreState<'_>,
    id: String,
    slot: String,
    intermediates_pem: String,
    root_pem: String,
) -> Answer<Value> {
    run(webview, &store, move |store| {
        let number = piv::slot_id(&slot).ok_or(EnrollmentError::KeyUnavailable)?;
        let in_use = security_key_slots_in_use(store)?;
        let (public_key, leaf, slot) = piv::with(|card| {
            let slot = piv::Slot {
                serial: card.serial().to_owned(),
                id: number,
            };
            if in_use.iter().any(|(used, _)| *used == slot) {
                return Err(EnrollmentError::KeyUnavailable);
            }
            let leaf = card
                .used()
                .into_iter()
                .find_map(|(id, certificate)| (id == number).then_some(certificate)?)
                .ok_or(EnrollmentError::InvalidCertificate)?;
            Ok((card.public_key(&slot)?, leaf, slot))
        })?;
        let identity = store.identity(&id)?;
        let status = identity.adopt(
            keys::piv_reference(&slot),
            KeySecurity::SecurityKey,
            public_key,
            leaf,
            intermediates_pem,
            root_pem,
        )?;
        #[cfg(windows)]
        install_certificate(store.deployment(&id)?, &identity.credentials()?)?;
        Ok(status_json(&status))
    })
    .await
}

/// Clear a retired slot of the security key that no deployment on this device
/// uses.
#[tauri::command(rename_all = "camelCase")]
async fn clear_security_key_slot(
    webview: Webview,
    store: StoreState<'_>,
    slot: String,
) -> Answer<Value> {
    run(webview, &store, move |store| {
        let id = piv::slot_id(&slot).ok_or(EnrollmentError::KeyUnavailable)?;
        let in_use = security_key_slots_in_use(store)?;
        piv::with(|card| {
            if in_use
                .iter()
                .any(|(used, _)| used.serial == card.serial() && used.id == id)
            {
                return Err(EnrollmentError::KeyUnavailable);
            }
            card.clear(id)
        })?;
        Ok(json!({}))
    })
    .await
}

#[tauri::command(rename_all = "camelCase")]
async fn status(webview: Webview, store: StoreState<'_>, id: String) -> Answer<Value> {
    run(webview, &store, move |store| {
        let identity = store.identity(&id)?;
        let mut value = status_json(&identity.status()?);
        if let Ok(credentials) = identity.credentials()
            && keys::piv_slot(&credentials.key_reference).is_some_and(|slot| !piv::present(&slot))
        {
            value["keyMissing"] = json!(true);
        }
        Ok(value)
    })
    .await
}

#[tauri::command(rename_all = "camelCase")]
async fn get_session(webview: Webview, store: StoreState<'_>, id: String) -> Answer<Value> {
    use enrollment_core::StateStorage;
    run(webview, &store, move |store| {
        let value = store
            .session(&id)?
            .read()?
            .map(|data| String::from_utf8_lossy(&data).into_owned());
        Ok(value.map_or_else(|| json!({}), |value| json!({ "value": value })))
    })
    .await
}

#[tauri::command(rename_all = "camelCase")]
async fn set_session(
    webview: Webview,
    store: StoreState<'_>,
    id: String,
    value: Option<String>,
) -> Answer<()> {
    use enrollment_core::StateStorage;
    run(webview, &store, move |store| {
        let session = store.session(&id)?;
        match value {
            Some(value) => session.write(value.into_bytes())?,
            None => session.remove()?,
        }
        Ok(())
    })
    .await
}

#[tauri::command(rename_all = "camelCase")]
async fn browser_open(
    webview: Webview,
    store: StoreState<'_>,
    id: String,
    url: String,
    probe: Option<browser::Probe>,
    bar_label: Option<String>,
) -> Answer<()> {
    let app = webview.app_handle().clone();
    run_parallel(webview, &store, move |store| {
        // The plugin reads the deployment domain from its own saved list.
        let deployment = store.serial().and_then(|_serial| store.deployment(&id))?;
        browser::open(&app, store, deployment, url, probe, None, bar_label)
    })
    .await
}

#[tauri::command(rename_all = "camelCase")]
async fn browser_close(webview: Webview, store: StoreState<'_>) -> Answer<()> {
    let app = webview.app_handle().clone();
    run_parallel(webview, &store, move |store| {
        browser::close(&app, store);
        Ok(())
    })
    .await
}

#[tauri::command(rename_all = "camelCase")]
async fn browser_parse_sign_in_link(
    webview: Webview,
    store: StoreState<'_>,
    link: String,
) -> Answer<Value> {
    run(webview, &store, move |store| {
        let (entries, link) = store.sign_in_targets(link)?;
        let host = url::Url::parse(&link.url)
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned))
            .unwrap_or_default();
        let ids: Vec<String> = entries.into_iter().map(|item| item.id).collect();
        Ok(json!({ "ids": ids, "host": host }))
    })
    .await
}

#[tauri::command(rename_all = "camelCase")]
async fn browser_sign_in(
    webview: Webview,
    store: StoreState<'_>,
    link: String,
    id: String,
    bar_label: Option<String>,
) -> Answer<()> {
    let app = webview.app_handle().clone();
    run_parallel(webview, &store, move |store| {
        // Check the link again. The first check was for the confirmation text only.
        let (entries, link) = store
            .serial()
            .and_then(|_serial| store.sign_in_targets(link))?;
        // The user selected the entry. It must belong to the deployment of the link.
        let deployment = entries
            .into_iter()
            .find(|item| item.id == id)
            .ok_or(EnrollmentError::InvalidSignInLink)?;
        let url = link.url.clone();
        browser::open(&app, store, deployment, url, None, Some(link), bar_label)
    })
    .await
}

/// Paint the title bar of the main window with the colour of the selected
/// deployment. With no selected deployment, the title bar has the colours of
/// the Windows theme. The app reads the selection itself, so it ignores the
/// colour that the web UI sends.
#[tauri::command(rename_all = "camelCase")]
async fn set_window_color(webview: Webview, store: StoreState<'_>) -> Answer<()> {
    let Some(window) = webview.app_handle().get_webview_window(MAIN_WINDOW) else {
        return Ok(());
    };
    run(webview, &store, move |store| {
        let list = store.catalog.current()?;
        let selected = list
            .selected
            .and_then(|id| list.deployments.into_iter().find(|item| item.id == id));
        // The main window shows the enrollment of the selected deployment. After
        // the enrollment, the deployment opens in its own window, and the main
        // window shows the deployment list.
        let enrolling = match &selected {
            Some(deployment) => {
                store.identity(&deployment.id)?.status()?.phase != IdentityPhase::Ready
            }
            None => false,
        };
        match selected {
            Some(deployment) if enrolling => caption::paint(&window, deployment.color),
            _ => caption::reset(&window),
        }
        Ok(())
    })
    .await
}

/// The `odenroll:` links that the app received. Each link comes once.
#[tauri::command(rename_all = "camelCase")]
async fn take_sign_in_links(webview: Webview, store: StoreState<'_>) -> Answer<Vec<String>> {
    run(webview, &store, |store| {
        let mut queue = store
            .links
            .lock()
            .map_err(|_| EnrollmentError::NativeFailure)?;
        Ok(std::mem::take(&mut *queue))
    })
    .await
}

#[derive(Serialize)]
struct HttpReply {
    status: u16,
    headers: Vec<(String, String)>,
    /// Base64.
    body: String,
}

const HTTP_BODY_LIMIT: u64 = 16 * 1024 * 1024;

/// One HTTPS request for the fetch bridge, with the system trust store.
#[tauri::command(rename_all = "camelCase")]
async fn http_request(
    webview: Webview,
    store: StoreState<'_>,
    url: String,
    method: String,
    headers: Vec<(String, String)>,
    body: Option<String>,
) -> Answer<HttpReply> {
    run_parallel(webview, &store, move |store| {
        let invalid = || PluginError::new("InvalidUrl", "The app sends HTTPS requests only.");
        if !url.starts_with("https://") {
            return Err(invalid());
        }
        let body = body
            .map(|body| STANDARD.decode(body))
            .transpose()
            .map_err(|_| invalid())?;
        let method = ureq::http::Method::from_bytes(method.as_bytes()).map_err(|_| invalid())?;
        let mut request = ureq::http::Request::builder().method(method).uri(&url);
        for (name, value) in &headers {
            request = request.header(name, value);
        }
        let request = request
            .body(body.unwrap_or_default())
            .map_err(|_| invalid())?;
        let mut response = store
            .http
            .run(request)
            .map_err(|_| PluginError::new("NetworkError", "The request failed."))?;
        let headers = response
            .headers()
            .iter()
            .filter_map(|(name, value)| Some((name.to_string(), value.to_str().ok()?.to_owned())))
            .collect();
        let body = response
            .body_mut()
            .with_config()
            .limit(HTTP_BODY_LIMIT)
            .read_to_vec()
            .map_err(|_| PluginError::new("NetworkError", "The reply was too large or broken."))?;
        Ok(HttpReply {
            status: response.status().as_u16(),
            headers,
            body: STANDARD.encode(body),
        })
    })
    .await
}

/// The commands of the plugins. Pass this to `tauri::Builder::invoke_handler`.
pub fn handler() -> impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        parse_invite,
        list_deployments,
        add_deployment,
        rename_deployment,
        select_deployment,
        remove_deployment,
        prepare_csr,
        install_chain,
        status,
        get_session,
        set_session,
        http_request,
        browser_open,
        browser_close,
        browser_parse_sign_in_link,
        browser_sign_in,
        take_sign_in_links,
        set_window_color,
        security_key,
        clear_security_key_slot,
        adopt_security_key_slot,
        install_security_key_support,
    ]
}
