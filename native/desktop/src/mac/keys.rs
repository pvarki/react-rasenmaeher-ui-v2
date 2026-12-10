//! The device key of one deployment: on a security key with PIV, or else a
//! P-384 key in the Secure Enclave.
//!
//! The Secure Enclave holds P-384 keys only, so the app makes no RSA key
//! there. A Mac without a Secure Enclave and without a security key gets no
//! key. The key reference holds the key blob of a Secure Enclave key, and the
//! core saves the reference in the protected identity state.
//!
//! The app makes a security key and signs with it through ykcs11, as on Linux.
//! WKWebView signs the TLS handshake through a key object of the app, which
//! calls ykcs11 too.

use std::{
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use enrollment_core::{
    DeviceKey, EnrollmentError, KeyAlgorithm, KeyProtection, KeyProvider, KeySecurity,
};

use super::{cardkey, enclave};
use crate::piv;

const REFERENCE: &str = "enclave:";
const PIV: &str = "piv:";
/// The state folder, for the files that name the security key slot of a key.
static DIRECTORY: OnceLock<PathBuf> = OnceLock::new();

/// Keep the slot files in the state folder. Call this before the first key.
pub fn configure(directory: &Path) {
    let _ = DIRECTORY.set(directory.to_owned());
}

/// The key reference of a security key slot.
pub fn piv_reference(slot: &piv::Slot) -> String {
    format!("{PIV}{}", slot.text())
}

/// The security key slot of a saved key reference.
pub fn piv_slot(reference: &str) -> Option<piv::Slot> {
    piv::Slot::parse(reference.strip_prefix(PIV)?)
}

/// The key of a saved key reference. A key on a security key takes its public
/// key from the certificate, so this call does not use the card.
pub fn open(reference: &str, leaf: &[u8]) -> Result<enclave::Object, EnrollmentError> {
    if let Some(slot) = piv_slot(reference) {
        return cardkey::new(
            enclave::certificate_key(leaf)?,
            Box::new(move |input| piv::with(|card| card.sign_prepared(&slot, input))),
        );
    }
    enclave_key(reference)
}

fn enclave_key(reference: &str) -> Result<enclave::Object, EnrollmentError> {
    let blob = reference
        .strip_prefix(REFERENCE)
        .and_then(|blob| STANDARD.decode(blob).ok())
        .ok_or(EnrollmentError::KeyUnavailable)?;
    enclave::open(&blob)
}

/// Ask for the PIN of a key on a security key now. Do not call this on the
/// main thread: the main thread must not wait for the card.
pub fn unlock(reference: &str) -> Result<(), EnrollmentError> {
    let Some(slot) = piv_slot(reference) else {
        return Ok(());
    };
    // Find the card before the PIN: ykcs11 logs the PIN out of the card when it
    // reads the card info of a card that it has not seen.
    if !piv::present(&slot) {
        return Err(EnrollmentError::KeyUnavailable);
    }
    piv::with(|card| card.unlock_slot(&slot))
}

/// The key of one deployment. The name comes from an id in the saved list. A
/// Secure Enclave key has no name.
struct MacKeys {
    name: String,
    /// Where this enrollment keeps the key: on the security key, or else on this
    /// computer. Decided at the first key request after a key removal.
    on_card: Mutex<Option<bool>>,
}

pub fn provider(name: String) -> Box<dyn KeyProvider> {
    Box::new(MacKeys {
        name,
        on_card: Mutex::new(None),
    })
}

// shortcut: the security key code here is a copy of `linux/keys.rs` and `keys.rs`,
// move it to `piv.rs` when one computer can build all three.
impl MacKeys {
    /// Whether this enrollment keeps the key on the security key: when one is
    /// plugged in at the first key request, as on Linux. The answer holds for
    /// every algorithm that the core tries.
    // shortcut: a plugged-in security key always wins, make it a choice of the user or the deployment before a release.
    fn on_card(&self) -> bool {
        let Ok(mut choice) = self.on_card.lock() else {
            return false;
        };
        *choice.get_or_insert_with(|| piv::with(|_| Ok(())).is_ok())
    }

    /// The file that names the security key slot of this key. A PIV key has no
    /// label, so the app keeps the slot to remove the key later.
    fn slot_file(&self) -> Result<PathBuf, EnrollmentError> {
        DIRECTORY
            .get()
            .map(|directory| directory.join(format!("{}.piv", self.name)))
            .ok_or(EnrollmentError::StorageUnavailable)
    }

    fn create_on_card(&self, algorithm: KeyAlgorithm) -> Result<DeviceKey, EnrollmentError> {
        self.remove()?;
        piv::with(|card| {
            let slot = card.generate(algorithm)?;
            let created = std::fs::write(self.slot_file()?, slot.text())
                .map_err(|_| EnrollmentError::StorageUnavailable)
                .and_then(|()| card.public_key(&slot));
            match created {
                Ok(public_key) => Ok(DeviceKey {
                    reference: piv_reference(&slot),
                    algorithm,
                    public_key,
                    security: KeySecurity::SecurityKey,
                }),
                Err(error) => {
                    let _ = card.remove(&slot);
                    Err(error)
                }
            }
        })
    }
}

impl KeyProvider for MacKeys {
    fn create(
        &self,
        algorithm: KeyAlgorithm,
        protection: KeyProtection,
    ) -> Result<DeviceKey, EnrollmentError> {
        match (algorithm, protection) {
            (_, KeyProtection::SecureElement) if self.on_card() => self.create_on_card(algorithm),
            // The user chose the security key: nothing weaker counts.
            _ if self.on_card() => Err(EnrollmentError::HardwareUnavailable),
            (KeyAlgorithm::EcdsaP384, KeyProtection::SecureElement) => {
                let (key, blob) = enclave::create()?;
                Ok(DeviceKey {
                    reference: format!("{REFERENCE}{}", STANDARD.encode(blob)),
                    algorithm,
                    public_key: enclave::public_key(&key)?,
                    security: KeySecurity::SecureEnclave,
                })
            }
            _ => Err(EnrollmentError::HardwareUnavailable),
        }
    }

    fn sign_csr(&self, reference: String, message: Vec<u8>) -> Result<Vec<u8>, EnrollmentError> {
        if let Some(slot) = piv_slot(&reference) {
            return piv::with(|card| card.sign(&slot, &message));
        }
        enclave::sign(&*enclave_key(&reference)?, &message)
    }

    /// Remove the key on the security key. A Secure Enclave key is in its blob
    /// only, and the core removes the blob with the identity state.
    fn remove(&self) -> Result<(), EnrollmentError> {
        // The user can plug in or remove the security key before the next key request.
        if let Ok(mut choice) = self.on_card.lock() {
            *choice = None;
        }
        let file = self.slot_file()?;
        if let Some(slot) = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| piv::Slot::parse(&text))
        {
            // shortcut: an unplugged security key keeps its key, ask the user to plug it in before a release.
            let _ = piv::with(|card| card.remove_unconfirmed(&slot));
            std::fs::remove_file(&file).map_err(|_| EnrollmentError::StorageUnavailable)?;
        }
        Ok(())
    }
}
