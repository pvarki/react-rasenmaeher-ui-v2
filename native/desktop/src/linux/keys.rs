//! The device key of one deployment: on a security key with PIV, in the TPM
//! through tpm2-pkcs11, or a software P-384 key that the protected identity
//! state keeps.
//!
//! Some TPMs create a key that they cannot use, so each new TPM key signs a
//! test message before the core gets it, as on Windows.

use base64::{Engine, engine::general_purpose::STANDARD};
use enrollment_core::{
    DeviceKey, EnrollmentError, KeyAlgorithm, KeyProtection, KeyProvider, KeySecurity,
};
use ring::{
    rand::SystemRandom,
    signature::{ECDSA_P384_SHA384_ASN1_SIGNING, EcdsaKeyPair, KeyPair},
};

use crate::{piv, tpm};

const PIV: &str = "piv:";
const TPM: &str = "tpm:";
const SOFTWARE: &str = "software:";

/// The key of a saved key reference, as WebKit takes it for a client certificate.
pub enum Key {
    /// A PKCS#11 URI.
    Uri(String),
    /// A PKCS#8 private key, in DER.
    Pkcs8(Vec<u8>),
}

fn decode(reference: &str, prefix: &str) -> Option<Vec<u8>> {
    STANDARD.decode(reference.strip_prefix(prefix)?).ok()
}

/// The key reference of a security key slot.
pub fn piv_reference(slot: &piv::Slot) -> String {
    format!("{PIV}{}", slot.text())
}

/// The security key slot of a saved key reference.
pub fn piv_slot(reference: &str) -> Option<piv::Slot> {
    piv::Slot::parse(reference.strip_prefix(PIV)?)
}

/// The GTK thread calls this in the TLS handshake, so it does not wait for the card.
pub fn open(reference: &str) -> Result<Key, EnrollmentError> {
    if let Some(slot) = piv_slot(reference) {
        // The URI carries the PIN that the card took, as the TPM URI does: each new
        // connection logs the PIN out of the card, and WebSockets cannot ask for it.
        // Opening the card also adds ykcs11 to p11-kit for the WebKit network process.
        let pin = piv::try_with(|card| card.checked_pin(&slot))?;
        let pin: String = pin
            .bytes()
            .map(|byte| match byte {
                b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' => char::from(byte).to_string(),
                _ => format!("%{byte:02X}"),
            })
            .collect();
        return Ok(Key::Uri(format!("{}?pin-value={pin}", slot.uri())));
    }
    if let Some(id) = decode(reference, TPM) {
        return tpm::with(|token| Ok(Key::Uri(token.key_uri(&id))));
    }
    decode(reference, SOFTWARE)
        .map(Key::Pkcs8)
        .ok_or(EnrollmentError::KeyUnavailable)
}

/// Ask for the PIN of a key on a security key now, before the deployment
/// window opens. The TLS handshake then does not wait for the user.
pub fn unlock(reference: &str) -> Result<(), EnrollmentError> {
    match piv_slot(reference) {
        Some(slot) => piv::with(|card| card.checked_pin(&slot)).map(drop),
        None => Ok(()),
    }
}

fn software(pkcs8: &[u8]) -> Result<EcdsaKeyPair, EnrollmentError> {
    EcdsaKeyPair::from_pkcs8(&ECDSA_P384_SHA384_ASN1_SIGNING, pkcs8, &SystemRandom::new())
        .map_err(|_| EnrollmentError::KeyUnavailable)
}

/// The key of one deployment. The name comes from an id in the saved list and
/// labels the TPM key.
struct LinuxKeys {
    name: String,
    /// Where this enrollment keeps the key: on the security key, or else on this
    /// computer. Decided at the first key request after a key removal.
    on_card: std::sync::Mutex<Option<bool>>,
}

pub fn provider(name: String) -> Box<dyn KeyProvider> {
    Box::new(LinuxKeys {
        name,
        on_card: std::sync::Mutex::new(None),
    })
}

impl LinuxKeys {
    /// Whether this enrollment keeps the key on the security key: when one is
    /// plugged in at the first key request. The answer holds for every
    /// algorithm that the core tries, so a security key that cannot make one
    /// algorithm gets the next one before the TPM gets a key.
    // shortcut: a plugged-in security key always wins, make it a choice of the user or the deployment before a release.
    fn on_card(&self) -> bool {
        let Ok(mut choice) = self.on_card.lock() else {
            return false;
        };
        *choice.get_or_insert_with(|| piv::with(|_| Ok(())).is_ok())
    }

    /// The file that names the security key slot of this key. A PIV key has no
    /// label, so the app keeps the slot to remove the key later.
    fn slot_file(&self) -> Result<std::path::PathBuf, EnrollmentError> {
        Ok(tpm::directory()?.join(format!("{}.piv", self.name)))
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
                    reference: format!("{PIV}{}", slot.text()),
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

    fn create_in_tpm(&self, algorithm: KeyAlgorithm) -> Result<DeviceKey, EnrollmentError> {
        tpm::with(|token| {
            token.remove(&self.name)?;
            let created = token.generate(&self.name, algorithm, false).and_then(|id| {
                // The core signs its CSR with SHA-384. A TPM that cannot do that is no use.
                token.sign(&id, b"test")?;
                Ok(DeviceKey {
                    reference: format!("{TPM}{}", STANDARD.encode(&id)),
                    algorithm,
                    public_key: token.public_key(&id)?,
                    security: KeySecurity::Tee,
                })
            });
            if created.is_err() {
                let _ = token.remove(&self.name);
            }
            created
        })
        .map_err(|_| EnrollmentError::HardwareUnavailable)
    }
}

impl KeyProvider for LinuxKeys {
    fn create(
        &self,
        algorithm: KeyAlgorithm,
        protection: KeyProtection,
    ) -> Result<DeviceKey, EnrollmentError> {
        match protection {
            KeyProtection::SecureElement if self.on_card() => self.create_on_card(algorithm),
            // The user chose the security key: nothing weaker counts.
            _ if self.on_card() => Err(EnrollmentError::HardwareUnavailable),
            KeyProtection::Tee => self.create_in_tpm(algorithm),
            // ring makes no RSA keys, so the software key is P-384 only.
            KeyProtection::Software if algorithm == KeyAlgorithm::EcdsaP384 => {
                self.remove()?;
                let pkcs8 = EcdsaKeyPair::generate_pkcs8(
                    &ECDSA_P384_SHA384_ASN1_SIGNING,
                    &SystemRandom::new(),
                )
                .map_err(|_| EnrollmentError::NativeFailure)?;
                Ok(DeviceKey {
                    reference: format!("{SOFTWARE}{}", STANDARD.encode(pkcs8.as_ref())),
                    algorithm,
                    public_key: software(pkcs8.as_ref())?.public_key().as_ref().to_vec(),
                    security: KeySecurity::Software,
                })
            }
            _ => Err(EnrollmentError::HardwareUnavailable),
        }
    }

    fn sign_csr(&self, reference: String, message: Vec<u8>) -> Result<Vec<u8>, EnrollmentError> {
        if let Some(slot) = piv_slot(&reference) {
            return piv::with(|card| card.sign(&slot, &message));
        }
        if let Some(id) = decode(&reference, TPM) {
            return tpm::with(|token| token.sign(&id, &message));
        }
        let pkcs8 = decode(&reference, SOFTWARE).ok_or(EnrollmentError::KeyUnavailable)?;
        software(&pkcs8)?
            .sign(&SystemRandom::new(), &message)
            .map(|signature| signature.as_ref().to_vec())
            .map_err(|_| EnrollmentError::KeyUnavailable)
    }

    /// Remove the security key or TPM key. A software key is in the identity
    /// state only, and the core removes it with the state.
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
        // Without the token, there is no TPM key to remove.
        match tpm::with(|token| Ok(token.remove(&self.name))) {
            Ok(removed) => removed,
            Err(_) => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use ring::signature::{
        ECDSA_P384_SHA384_ASN1, RSA_PKCS1_2048_8192_SHA384, UnparsedPublicKey,
        VerificationAlgorithm,
    };

    use super::*;

    fn check(algorithm: KeyAlgorithm, protection: KeyProtection) {
        let directory = std::env::temp_dir().join(format!("od-keys-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).expect("directory");
        crate::tpm::configure(&directory);
        // A plugged-in security key must not change what the test checks.
        let keys = LinuxKeys {
            name: format!("opendefence-client-{}", uuid::Uuid::new_v4()),
            on_card: std::sync::Mutex::new(Some(false)),
        };
        let key = keys.create(algorithm, protection).expect("key");
        let signature = keys
            .sign_csr(key.reference.clone(), b"csr".to_vec())
            .expect("sign");
        let verify: &dyn VerificationAlgorithm = match algorithm {
            KeyAlgorithm::EcdsaP384 => &ECDSA_P384_SHA384_ASN1,
            _ => &RSA_PKCS1_2048_8192_SHA384,
        };
        UnparsedPublicKey::new(verify, &key.public_key)
            .verify(b"csr", &signature)
            .expect("verify");
        assert!(open(&key.reference).is_ok());
        keys.remove().expect("remove");
    }

    #[test]
    fn a_software_key_signs_with_p384() {
        check(KeyAlgorithm::EcdsaP384, KeyProtection::Software);
    }

    /// This test needs a TPM with tpm2-pkcs11 and a resource manager, such as
    /// swtpm behind `tpm2-abrmd --session` and `TPM2_PKCS11_TCTI=tabrmd:bus_type=session`.
    /// swtpm can make the same RSA key again, so run this test in a process of
    /// its own: the state test makes an RSA key too.
    #[test]
    #[ignore]
    fn tpm_keys_sign_with_sha384() {
        check(KeyAlgorithm::EcdsaP384, KeyProtection::Tee);
        check(KeyAlgorithm::Rsa2048, KeyProtection::Tee);
    }
}
