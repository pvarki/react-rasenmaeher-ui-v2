//! The device key of one deployment: in the TPM through tpm2-pkcs11, or a
//! software P-384 key that the protected identity state keeps.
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

use crate::tpm;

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

pub fn open(reference: &str) -> Result<Key, EnrollmentError> {
    if let Some(id) = decode(reference, TPM) {
        return tpm::with(|token| Ok(Key::Uri(token.key_uri(&id))));
    }
    decode(reference, SOFTWARE)
        .map(Key::Pkcs8)
        .ok_or(EnrollmentError::KeyUnavailable)
}

fn software(pkcs8: &[u8]) -> Result<EcdsaKeyPair, EnrollmentError> {
    EcdsaKeyPair::from_pkcs8(&ECDSA_P384_SHA384_ASN1_SIGNING, pkcs8, &SystemRandom::new())
        .map_err(|_| EnrollmentError::KeyUnavailable)
}

/// The key of one deployment. The name comes from an id in the saved list and
/// labels the TPM key.
struct LinuxKeys {
    name: String,
}

pub fn provider(name: String) -> Box<dyn KeyProvider> {
    Box::new(LinuxKeys { name })
}

impl LinuxKeys {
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
        if let Some(id) = decode(&reference, TPM) {
            return tpm::with(|token| token.sign(&id, &message));
        }
        let pkcs8 = decode(&reference, SOFTWARE).ok_or(EnrollmentError::KeyUnavailable)?;
        software(&pkcs8)?
            .sign(&SystemRandom::new(), &message)
            .map(|signature| signature.as_ref().to_vec())
            .map_err(|_| EnrollmentError::KeyUnavailable)
    }

    /// Remove the TPM key. A software key is in the identity state only, and the
    /// core removes it with the state.
    fn remove(&self) -> Result<(), EnrollmentError> {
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
        let keys = provider(format!("opendefence-client-{}", uuid::Uuid::new_v4()));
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
