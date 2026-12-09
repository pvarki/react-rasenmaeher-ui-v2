//! Keys on a security key with PIV, such as a YubiKey, through ykcs11.
//!
//! The app makes each key in a free retired slot (82 to 95). It never touches
//! the slots 9a, 9c, 9d and 9e, which other programs use, nor a retired slot
//! that holds a key or a certificate. On Linux, the WebKit network process
//! opens the key through its PKCS#11 URI, so p11-kit must list ykcs11: the app
//! adds a module file for the user. On Windows, WebView2 opens the key through
//! the YubiKey minidriver. On macOS, the app signs for WKWebView itself, in the
//! same card session as all other card work.
//!
//! Key generation needs the PIV management key: the default key, or a key that
//! the card keeps behind the PIN, as Yubico Authenticator sets it up. ykcs11
//! reads that key itself when the SO logs in with the PIN. Signatures need the
//! PIN. The app asks for it, and keeps it only while the card session is open.

use std::sync::{Mutex, MutexGuard, OnceLock};

use cryptoki::{
    context::Pkcs11,
    error::{Error, RvError},
    object::{Attribute, CertificateType, ObjectClass},
    session::{Session, UserType},
    types::AuthPin,
};
use enrollment_core::{EnrollmentError, KeyAlgorithm};

use crate::p11::{self, unavailable};
use crate::pin;

/// The ykcs11 library of yubico-piv-tool.
#[cfg(target_os = "linux")]
const MODULE: &str = "libykcs11.so.2";
#[cfg(windows)]
const MODULE: &str = "libykcs11.dll";
#[cfg(target_os = "macos")]
const MODULE: &str = "libykcs11.dylib";
/// The ykcs11 ids of the retired key slots 82 to 95.
const RETIRED: std::ops::RangeInclusive<u8> = 5..=24;
/// The default PIV management key, the SO PIN of ykcs11.
// shortcut: a custom management key without PIN protection is not supported, ask for it if users need that.
const MANAGEMENT_KEY: &str = "010203040506070801020304050607080102030405060708";

static CONTEXT: OnceLock<Pkcs11> = OnceLock::new();
/// One load at a time: a second context of the same module would finalize it.
static LOADING: Mutex<()> = Mutex::new(());
static OPEN: Mutex<Option<Card>> = Mutex::new(None);

/// The ykcs11 context. A failed load is tried again on the next call, so the
/// app finds ykcs11 when the user installs it while the app runs.
fn context() -> Result<&'static Pkcs11, EnrollmentError> {
    if let Some(context) = CONTEXT.get() {
        return Ok(context);
    }
    let _loading = LOADING.lock().map_err(|_| EnrollmentError::NativeFailure)?;
    if let Some(context) = CONTEXT.get() {
        return Ok(context);
    }
    let context = p11::load(MODULE).ok_or(EnrollmentError::HardwareUnavailable)?;
    #[cfg(target_os = "linux")]
    register_module();
    Ok(CONTEXT.get_or_init(|| context))
}

/// Whether ykcs11 loads.
#[cfg(windows)]
pub fn installed() -> bool {
    context().is_ok()
}

/// A key on a card: the serial number of the card and the ykcs11 id of the slot.
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub serial: String,
    pub id: u8,
}

/// The PIV name of a retired slot, such as "82", from its ykcs11 id.
pub fn slot_name(id: u8) -> String {
    format!("{:x}", 0x82 + id - RETIRED.start())
}

/// The ykcs11 id of a retired slot from its PIV name.
pub fn slot_id(name: &str) -> Option<u8> {
    let number = u8::from_str_radix(name, 16).ok()?.checked_sub(0x82)?;
    let id = RETIRED.start().checked_add(number)?;
    RETIRED.contains(&id).then_some(id)
}

/// Whether a card is plugged in. This does not read the token info, which
/// would log the PIN out of the card.
pub fn card_present() -> bool {
    context().is_ok_and(|context| {
        context
            .get_slots_with_token()
            .is_ok_and(|slots| !slots.is_empty())
    })
}

impl Slot {
    /// The text form, as the key reference and the slot file keep it.
    pub fn text(&self) -> String {
        format!("{}:{}", self.serial, self.id)
    }

    pub fn parse(text: &str) -> Option<Self> {
        let (serial, id) = text.trim().split_once(':')?;
        let id = id.parse().ok().filter(|id| RETIRED.contains(id))?;
        (!serial.is_empty() && serial.chars().all(|c| c.is_ascii_alphanumeric())).then(|| Self {
            serial: serial.to_owned(),
            id,
        })
    }

    /// The PKCS#11 URI of the private key, for the WebKit network process.
    #[cfg(target_os = "linux")]
    pub fn uri(&self) -> String {
        format!(
            "pkcs11:serial={};id={};type=private",
            self.serial,
            p11::uri_id(&[self.id])
        )
    }
}

/// The card that is plugged in, with a session.
pub struct Card {
    session: Session,
    serial: String,
    user: bool,
    /// The PIN the user gave in this session. A refused PIN is dropped, so the
    /// app never tries it again: the card locks after a few wrong tries.
    pin: Option<String>,
}

/// Run work with the card. A failure closes the session, so the next call
/// opens it again, for example after the user plugs the card in again.
pub fn with<T>(
    work: impl FnOnce(&mut Card) -> Result<T, EnrollmentError>,
) -> Result<T, EnrollmentError> {
    run(
        OPEN.lock().map_err(|_| EnrollmentError::NativeFailure)?,
        work,
    )
}

/// Run work with the card, or fail if other work holds it. The GTK thread
/// must not wait for the card: the work there can wait for a GTK dialog.
#[cfg(target_os = "linux")]
pub fn try_with<T>(
    work: impl FnOnce(&mut Card) -> Result<T, EnrollmentError>,
) -> Result<T, EnrollmentError> {
    run(
        OPEN.try_lock()
            .map_err(|_| EnrollmentError::KeyUnavailable)?,
        work,
    )
}

fn run<T>(
    mut open: MutexGuard<Option<Card>>,
    work: impl FnOnce(&mut Card) -> Result<T, EnrollmentError>,
) -> Result<T, EnrollmentError> {
    if open.is_none() {
        *open = Some(Card::open(None)?);
    }
    let card = open.as_mut().ok_or(EnrollmentError::NativeFailure)?;
    let result = work(card);
    if result.is_err() {
        *open = None;
    }
    result
}

/// The reader where each card was last seen, by serial number.
static READERS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// Whether the card of this slot is plugged in. ykcs11 logs the PIN out of
/// the card each time it reads the token info, also for the WebKit network
/// process, so the app reads it only to find the reader of the card. After
/// that, it asks only whether that reader holds a token.
pub fn present(slot: &Slot) -> bool {
    let Ok(context) = context() else { return false };
    let Ok(slots) = context.get_slots_with_token() else {
        return false;
    };
    let reader = |found| {
        context
            .get_slot_info(found)
            .map(|info| info.slot_description().trim().to_owned())
            .ok()
    };
    let Ok(mut readers) = READERS.lock() else {
        return false;
    };
    let known = readers
        .iter()
        .find(|(serial, _)| *serial == slot.serial)
        .map(|(_, name)| name.clone());
    if known.is_some_and(|name| {
        slots
            .iter()
            .any(|found| reader(*found).as_ref() == Some(&name))
    }) {
        return true;
    }
    // The card is new or in another reader: find it by its serial number.
    let Some(name) = slots.into_iter().find_map(|found| {
        let info = context.get_token_info(found).ok()?;
        (info.serial_number().trim() == slot.serial)
            .then(|| reader(found))
            .flatten()
    }) else {
        return false;
    };
    readers.retain(|(serial, _)| *serial != slot.serial);
    readers.push((slot.serial.clone(), name));
    true
}

/// Close the card session and drop the PIN, as after the card was removed.
pub fn forget() {
    if let Ok(mut open) = OPEN.lock() {
        *open = None;
    }
}

impl Card {
    /// Open the card with this serial number, or else the first card.
    fn open(wanted: Option<&str>) -> Result<Self, EnrollmentError> {
        let context = context()?;
        let (slot, serial) = context
            .get_slots_with_token()
            .map_err(unavailable)?
            .into_iter()
            .find_map(|slot| {
                let info = context.get_token_info(slot).ok()?;
                let serial = info.serial_number().trim().to_owned();
                wanted
                    .is_none_or(|wanted| wanted == serial)
                    .then_some((slot, serial))
            })
            .ok_or(EnrollmentError::HardwareUnavailable)?;
        let session = context.open_rw_session(slot).map_err(unavailable)?;
        Ok(Self {
            session,
            serial,
            user: false,
            pin: None,
        })
    }

    pub fn serial(&self) -> &str {
        &self.serial
    }

    fn has(&self, class: ObjectClass, id: u8) -> bool {
        p11::find(&self.session, class, Attribute::Id(vec![id])).is_some()
    }

    /// A slot is free without a certificate. A key without a certificate is
    /// one that the app overwrote to clear the slot: key generation through
    /// ykcs11 always writes a certificate.
    fn free(&self, id: u8) -> bool {
        !self.has(ObjectClass::CERTIFICATE, id)
    }

    /// The retired slots in use, with the certificate of each, if it has one.
    pub fn used(&self) -> Vec<(u8, Option<Vec<u8>>)> {
        RETIRED
            .filter(|id| !self.free(*id))
            .map(|id| {
                let certificate = p11::find(
                    &self.session,
                    ObjectClass::CERTIFICATE,
                    Attribute::Id(vec![id]),
                )
                .and_then(|object| {
                    self.session
                        .get_attributes(object, &[cryptoki::object::AttributeType::Value])
                        .ok()?
                        .into_iter()
                        .find_map(|attribute| match attribute {
                            Attribute::Value(der) => Some(der),
                            _ => None,
                        })
                });
                (id, certificate)
            })
            .collect()
    }

    /// Keep the device certificate in the slot of its key, so the slot shows
    /// which deployment and callsign the key belongs to.
    pub fn store_certificate(&mut self, slot: &Slot, der: &[u8]) -> Result<(), EnrollmentError> {
        self.check(slot)?;
        self.as_officer(|session| {
            destroy(session, ObjectClass::CERTIFICATE, slot.id)?;
            session
                .create_object(&[
                    Attribute::Class(ObjectClass::CERTIFICATE),
                    Attribute::CertificateType(CertificateType::X_509),
                    Attribute::Token(true),
                    Attribute::Id(vec![slot.id]),
                    Attribute::Value(der.to_vec()),
                ])
                .map(|_| ())
                .map_err(|_| EnrollmentError::KeyUnavailable)
        })?;
        self.slots_changed();
        Ok(())
    }

    /// Make Windows read the slots again. The minidriver then shows the
    /// certificate of a new slot and drops a cleared slot. A failure leaves the
    /// slot as it is: the app then finds no key for the certificate.
    fn slots_changed(&self) {
        #[cfg(windows)]
        if crate::chuid::renew(&self.serial, self.pin.as_deref()).is_err() {
            eprintln!("The app could not write a new CHUID to the security key.");
        }
    }

    fn login(&mut self, kind: UserType, pin: &str) -> Result<(), EnrollmentError> {
        match self
            .session
            .login(kind, Some(&AuthPin::new(pin.to_owned())))
        {
            Ok(()) | Err(Error::Pkcs11(RvError::UserAlreadyLoggedIn, _)) => Ok(()),
            Err(_) => Err(EnrollmentError::KeyUnavailable),
        }
    }

    /// Log in with the PIN, asking the user for it if this session has none.
    fn login_with_pin(&mut self, kind: UserType) -> Result<(), EnrollmentError> {
        let pin = match self.pin.take() {
            Some(pin) => pin,
            None => pin::ask("Enter the PIN of your security key.")
                .ok_or(EnrollmentError::KeyUnavailable)?,
        };
        self.login(kind, &pin)?;
        self.pin = Some(pin);
        Ok(())
    }

    /// Run work as the SO: with the default management key, or else with the
    /// PIN, which unlocks the management key that the card keeps.
    fn as_officer<T>(
        &mut self,
        work: impl FnOnce(&Session) -> Result<T, EnrollmentError>,
    ) -> Result<T, EnrollmentError> {
        if self.user {
            let _ = self.session.logout();
            self.user = false;
        }
        if self.login(UserType::So, MANAGEMENT_KEY).is_err() {
            self.login_with_pin(UserType::So)?;
        }
        let result = work(&self.session);
        let _ = self.session.logout();
        result
    }

    /// Make a key pair in a free retired slot.
    pub fn generate(&mut self, algorithm: KeyAlgorithm) -> Result<Slot, EnrollmentError> {
        let id = RETIRED
            .clone()
            .find(|id| self.free(*id))
            .ok_or(EnrollmentError::HardwareUnavailable)?;
        let common = [Attribute::Token(true), Attribute::Id(vec![id])];
        let (mechanism, public, private) = p11::key_pair(algorithm, &common, Attribute::Sign(true));
        self.as_officer(|session| {
            session
                .generate_key_pair(&mechanism, &public, &private)
                .map_err(unavailable)
        })?;
        Ok(Slot {
            serial: self.serial.clone(),
            id,
        })
    }

    /// Switch to the card of the slot when several cards are plugged in. The
    /// PIN of the other card stays behind.
    fn check(&mut self, slot: &Slot) -> Result<(), EnrollmentError> {
        if slot.serial != self.serial {
            *self = Self::open(Some(&slot.serial)).map_err(|_| EnrollmentError::KeyUnavailable)?;
        }
        Ok(())
    }

    pub fn public_key(&mut self, slot: &Slot) -> Result<Vec<u8>, EnrollmentError> {
        self.check(slot)?;
        p11::public_key(&self.session, &[slot.id])
    }

    /// Whether the slot still holds this key, given as an SPKI or a raw key.
    pub fn holds(&mut self, slot: &Slot, key: &[u8]) -> Result<bool, EnrollmentError> {
        Ok(enrollment_core::same_key(&self.public_key(slot)?, key))
    }

    /// Log in as the user. The first login of a session asks for the PIN.
    fn unlock(&mut self) -> Result<(), EnrollmentError> {
        if !self.user {
            self.login_with_pin(UserType::User)?;
            self.user = true;
        }
        Ok(())
    }

    /// Sign with SHA-384. The first signature of a session asks for the PIN.
    pub fn sign(&mut self, slot: &Slot, message: &[u8]) -> Result<Vec<u8>, EnrollmentError> {
        self.check(slot)?;
        self.unlock()?;
        p11::sign(&self.session, &[slot.id], message)
    }

    /// Ask for the PIN now, so a later TLS handshake does not wait for the user.
    #[cfg(target_os = "macos")]
    pub fn unlock_slot(&mut self, slot: &Slot) -> Result<(), EnrollmentError> {
        self.check(slot)?;
        self.unlock()
    }

    /// Sign a digest or a padded block for the Security framework.
    #[cfg(target_os = "macos")]
    pub fn sign_prepared(&mut self, slot: &Slot, input: &[u8]) -> Result<Vec<u8>, EnrollmentError> {
        self.check(slot)?;
        self.unlock()?;
        p11::sign_prepared(&self.session, &[slot.id], input)
    }

    /// The PIN of this session, checked on the card. Asks the user if there is
    /// none. WebKit gets only a PIN that the card took, so each new TLS
    /// connection does not ask again or use up a PIN try.
    #[cfg(target_os = "linux")]
    pub fn checked_pin(&mut self, slot: &Slot) -> Result<String, EnrollmentError> {
        self.check(slot)?;
        if !self.user {
            self.login_with_pin(UserType::User)?;
            self.user = true;
        }
        self.pin.clone().ok_or(EnrollmentError::KeyUnavailable)
    }

    /// Remove the key and the certificate of the slot.
    pub fn remove(&mut self, slot: &Slot) -> Result<(), EnrollmentError> {
        self.check(slot)?;
        self.clear(slot.id)
    }

    /// Remove the key of a slot file that no saved key confirms, such as after an
    /// aborted enrollment. A slot with a deployment certificate stays: another
    /// deployment can have taken the slot since.
    pub fn remove_unconfirmed(&mut self, slot: &Slot) -> Result<(), EnrollmentError> {
        self.check(slot)?;
        let enrolled = self.used().into_iter().any(|(id, certificate)| {
            id == slot.id
                && certificate
                    .as_deref()
                    .and_then(crate::certificate_names)
                    .is_some()
        });
        if enrolled {
            return Ok(());
        }
        self.clear(slot.id)
    }

    /// Clear a retired slot. ykcs11 deletes only the certificate of a key, not
    /// the key, so the app writes a new key over it, and the old key is gone.
    pub fn clear(&mut self, id: u8) -> Result<(), EnrollmentError> {
        if !RETIRED.contains(&id) {
            return Err(EnrollmentError::KeyUnavailable);
        }
        self.as_officer(|session| {
            let common = [Attribute::Token(true), Attribute::Id(vec![id])];
            let (mechanism, public, private) =
                p11::key_pair(KeyAlgorithm::EcdsaP384, &common, Attribute::Sign(true));
            session
                .generate_key_pair(&mechanism, &public, &private)
                .map_err(|_| EnrollmentError::KeyUnavailable)?;
            // Key generation also writes a certificate.
            destroy(session, ObjectClass::CERTIFICATE, id)
        })?;
        self.slots_changed();
        Ok(())
    }
}

fn destroy(session: &Session, class: ObjectClass, id: u8) -> Result<(), EnrollmentError> {
    for object in p11::matching(session, &[Attribute::Class(class), Attribute::Id(vec![id])])? {
        session
            .destroy_object(object)
            .map_err(|_| EnrollmentError::KeyUnavailable)?;
    }
    Ok(())
}

/// Add ykcs11 to the p11-kit modules of the user, so the WebKit network process
/// can open the keys.
#[cfg(target_os = "linux")]
fn register_module() {
    use std::{
        fs,
        path::{Path, PathBuf},
    };
    let Some(config) = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".config")))
    else {
        return;
    };
    // p11-kit looks for a bare file name in its own folder, where ykcs11 is not:
    // name the file that the app loaded.
    let Some(module) = fs::read_to_string("/proc/self/maps").ok().and_then(|maps| {
        maps.lines()
            .filter_map(|line| line.split_whitespace().nth(5))
            .find(|path| path.contains("/libykcs11.so"))
            .map(str::to_owned)
    }) else {
        return;
    };
    let folder = config.join("pkcs11/modules");
    let _ = fs::create_dir_all(&folder).and_then(|()| {
        fs::write(
            folder.join("opendefence-ykcs11.module"),
            format!("module: {module}\ncritical: no\n"),
        )
    });
}

#[cfg(test)]
mod tests {
    use super::Slot;

    #[test]
    fn a_slot_reads_back_and_rejects_other_slots() {
        let slot = Slot {
            serial: "12345678".into(),
            id: 7,
        };
        assert_eq!(Slot::parse(&slot.text()), Some(slot.clone()));
        #[cfg(target_os = "linux")]
        assert_eq!(slot.uri(), "pkcs11:serial=12345678;id=%07;type=private");
        // The app never uses 9a (1), 9c (2), 9d (3), 9e (4) or f9 (25).
        assert_eq!(Slot::parse("12345678:1"), None);
        assert_eq!(Slot::parse("12345678:25"), None);
        assert_eq!(Slot::parse("1234;5678:7"), None);
        assert_eq!(super::slot_name(5), "82");
        assert_eq!(super::slot_name(24), "95");
        assert_eq!(super::slot_id("82"), Some(5));
        assert_eq!(super::slot_id("95"), Some(24));
        assert_eq!(super::slot_id("9a"), None);
        assert_eq!(super::slot_id("81"), None);
    }

    /// This test needs a security key and ykcs11. It asks for no PIN and
    /// writes nothing. WKWebView needs the raw RSA operation for RSA keys.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn the_card_offers_the_requests_of_the_security_framework() {
        use cryptoki::mechanism::MechanismType;
        let context = super::context().expect("ykcs11");
        let slot = context.get_slots_with_token().expect("slots")[0];
        let offered = context.get_mechanism_list(slot).expect("mechanisms");
        assert!(offered.contains(&MechanismType::RSA_X_509));
        assert!(offered.contains(&MechanismType::ECDSA));
        let used = super::with(|card| Ok(card.used())).expect("card");
        println!(
            "slots in use: {:?}",
            used.iter()
                .map(|(id, _)| super::slot_name(*id))
                .collect::<Vec<_>>()
        );
    }
}
