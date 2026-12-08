//! The device key of one deployment: a P-384 key in the Secure Enclave.
//!
//! The Secure Enclave holds P-384 keys only, so the app makes no RSA key. A Mac
//! without a Secure Enclave gets no key. The key reference holds the key blob,
//! and the core saves the reference in the protected identity state.

use base64::{Engine, engine::general_purpose::STANDARD};
use enrollment_core::{
    DeviceKey, EnrollmentError, KeyAlgorithm, KeyProtection, KeyProvider, KeySecurity,
};

use super::enclave;

const REFERENCE: &str = "enclave:";

/// The key of a saved key reference.
pub fn open(reference: &str) -> Result<enclave::Object, EnrollmentError> {
    let blob = reference
        .strip_prefix(REFERENCE)
        .and_then(|blob| STANDARD.decode(blob).ok())
        .ok_or(EnrollmentError::KeyUnavailable)?;
    enclave::open(&blob)
}

struct EnclaveKeys;

/// The keys of one deployment. A Secure Enclave key has no name.
pub fn provider(_name: String) -> Box<dyn KeyProvider> {
    Box::new(EnclaveKeys)
}

impl KeyProvider for EnclaveKeys {
    fn create(
        &self,
        algorithm: KeyAlgorithm,
        protection: KeyProtection,
    ) -> Result<DeviceKey, EnrollmentError> {
        if (algorithm, protection) != (KeyAlgorithm::EcdsaP384, KeyProtection::SecureElement) {
            return Err(EnrollmentError::HardwareUnavailable);
        }
        let (key, blob) = enclave::create()?;
        Ok(DeviceKey {
            reference: format!("{REFERENCE}{}", STANDARD.encode(blob)),
            algorithm,
            public_key: enclave::public_key(&key)?,
            security: KeySecurity::SecureEnclave,
        })
    }

    fn sign_csr(&self, reference: String, message: Vec<u8>) -> Result<Vec<u8>, EnrollmentError> {
        let key = open(&reference)?;
        enclave::sign(&key, &message)
    }

    /// The key is in its blob only. The core removes the blob with the identity state.
    fn remove(&self) -> Result<(), EnrollmentError> {
        Ok(())
    }
}
