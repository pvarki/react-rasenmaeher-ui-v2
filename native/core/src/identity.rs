use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, TryLockError},
    time::SystemTime,
};

use rustls_pki_types::CertificateDer;
use serde::{Deserialize, Serialize};

use crate::{
    EnrollmentError, KeyAlgorithm, KeyProvider, KeySecurity, StateStorage,
    certificate::{
        DeviceKey, certificates, create_csr, leaf_key, not_after_millis, strongest_key,
        trusted_root, validate_identity,
    },
};

const STATE_VERSION: u32 = 2;

/// The device key and the certificate of one deployment.
#[derive(uniffi::Object)]
pub struct Identity {
    storage: Box<dyn StateStorage>,
    keys: Box<dyn KeyProvider>,
    operation: Mutex<()>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum IdentityPhase {
    None,
    CsrReady,
    Ready,
}

#[derive(uniffi::Record)]
pub struct IdentityStatus {
    pub phase: IdentityPhase,
    pub common_name: Option<String>,
    pub algorithm: Option<KeyAlgorithm>,
    pub key_security: Option<KeySecurity>,
    /// End of the certificate validity in milliseconds since the Unix epoch.
    pub not_after: Option<u64>,
    /// The key came with its certificate from another device, so removing the
    /// entry leaves the key where it is.
    pub adopted: bool,
}

#[derive(uniffi::Record)]
pub struct PreparedCsr {
    pub status: IdentityStatus,
    pub csr_pem: String,
}

/// What the deployment browser needs to answer a client certificate request.
#[derive(uniffi::Record)]
pub struct Credentials {
    pub common_name: String,
    pub key_reference: String,
    /// The leaf certificate first, then its intermediates, in DER.
    pub certificate_chain: Vec<Vec<u8>>,
}

/// The saved key of a deployment, also before approval and after expiry.
pub struct SavedKey {
    pub key_reference: String,
    pub spki: Vec<u8>,
    /// The saved leaf certificate, checked or not.
    pub leaf: Option<Vec<u8>>,
}

#[derive(Serialize, Deserialize)]
struct Record {
    version: u32,
    common_name: String,
    key_reference: String,
    key_security: KeySecurity,
    algorithm: KeyAlgorithm,
    spki: Vec<u8>,
    root: Vec<u8>,
    csr: String,
    #[serde(default)]
    chain: Option<Vec<Vec<u8>>>,
}

#[uniffi::export]
impl Identity {
    #[uniffi::constructor]
    pub fn new(storage: Box<dyn StateStorage>, keys: Box<dyn KeyProvider>) -> Self {
        Self {
            storage,
            keys,
            operation: Mutex::new(()),
        }
    }

    /// Return the saved request for the same common name. Make a new key and a new
    /// request for a new common name. Reject the call when a certificate is installed.
    pub fn prepare_csr(
        &self,
        common_name: String,
        root_pem: String,
    ) -> Result<PreparedCsr, EnrollmentError> {
        let _operation = self.lock()?;
        let saved = self.load()?;
        if let Some(record) = &saved {
            if record.chain.is_some() {
                return Err(EnrollmentError::ActiveEnrollment);
            }
            if record.common_name == common_name {
                return Ok(PreparedCsr {
                    status: record.status(),
                    csr_pem: record.csr.clone(),
                });
            }
        }
        let root = trusted_root(root_pem.as_bytes())?;
        // A new common name, such as after a refused callsign, keeps the key: it
        // has no certificate yet, and a security key takes long to make one.
        let key = match saved {
            Some(record) => DeviceKey {
                reference: record.key_reference,
                algorithm: record.algorithm,
                public_key: record.spki,
                security: record.key_security,
            },
            None => strongest_key(self.keys.as_ref())?,
        };
        let csr = create_csr(&common_name, &key, self.keys.as_ref())?;
        let record = Record {
            version: STATE_VERSION,
            common_name,
            key_reference: key.reference,
            key_security: key.security,
            algorithm: key.algorithm,
            spki: csr.spki,
            root: root.to_vec(),
            csr: csr.pem,
            chain: None,
        };
        self.save(&record)?;
        Ok(PreparedCsr {
            status: record.status(),
            csr_pem: record.csr,
        })
    }

    /// Use a key that has a certificate already, such as a key on a security key
    /// that another device enrolled. The certificate must lead to the root of
    /// this deployment. The deployment checks that this device has the key.
    pub fn adopt(
        &self,
        key_reference: String,
        key_security: KeySecurity,
        public_key: Vec<u8>,
        leaf: Vec<u8>,
        intermediates_pem: String,
        root_pem: String,
    ) -> Result<IdentityStatus, EnrollmentError> {
        let _operation = self.lock()?;
        if self.load()?.is_some() {
            return Err(EnrollmentError::ActiveEnrollment);
        }
        let root = trusted_root(root_pem.as_bytes())?;
        let (common_name, spki, algorithm) = leaf_key(&leaf, &public_key)?;
        let chain: Vec<_> = std::iter::once(CertificateDer::from(leaf))
            .chain(certificates(intermediates_pem.as_bytes())?)
            .collect();
        let mut record = Record {
            version: STATE_VERSION,
            common_name,
            key_reference,
            key_security,
            algorithm,
            spki,
            root: root.to_vec(),
            // No request: the key has its certificate.
            csr: String::new(),
            chain: None,
        };
        record.chain = Some(record.validate(&chain)?);
        self.save(&record)?;
        Ok(record.status())
    }

    /// The reference of the saved key, also before approval and after expiry.
    pub fn key_reference(&self) -> Result<Option<String>, EnrollmentError> {
        Ok(self.saved_key()?.map(|saved| saved.key_reference))
    }

    /// Check the chain against the saved root, public key and common name. Then save it.
    pub fn install_chain(&self, chain_pem: String) -> Result<IdentityStatus, EnrollmentError> {
        let _operation = self.lock()?;
        let mut record = self.load()?.ok_or(EnrollmentError::InvalidCertificate)?;
        record.chain = Some(record.validate(&certificates(chain_pem.as_bytes())?)?);
        self.save(&record)?;
        Ok(record.status())
    }

    pub fn status(&self) -> Result<IdentityStatus, EnrollmentError> {
        let _operation = self.lock()?;
        Ok(self.load()?.map_or(
            IdentityStatus {
                phase: IdentityPhase::None,
                common_name: None,
                algorithm: None,
                key_security: None,
                not_after: None,
                adopted: false,
            },
            |record| record.status(),
        ))
    }

    /// Check the saved chain again and return it with the key reference.
    pub fn credentials(&self) -> Result<Credentials, EnrollmentError> {
        let _operation = self.lock()?;
        let record = self.load()?.ok_or(EnrollmentError::KeyUnavailable)?;
        let saved = record
            .chain
            .as_ref()
            .ok_or(EnrollmentError::KeyUnavailable)?;
        let chain: Vec<_> = saved
            .iter()
            .map(|der| CertificateDer::from(der.as_slice()))
            .collect();
        Ok(Credentials {
            certificate_chain: record.validate(&chain)?,
            common_name: record.common_name,
            key_reference: record.key_reference,
        })
    }

    pub fn remove(&self) -> Result<(), EnrollmentError> {
        let _operation = self.lock()?;
        self.keys.remove()?;
        self.storage.remove()
    }
}

impl Identity {
    /// The saved key without a check of the chain, so the caller knows which
    /// key this deployment owns while it waits for approval or has expired.
    pub fn saved_key(&self) -> Result<Option<SavedKey>, EnrollmentError> {
        let _operation = self.lock()?;
        Ok(self.load()?.map(|record| SavedKey {
            leaf: record.chain.and_then(|chain| chain.into_iter().next()),
            key_reference: record.key_reference,
            spki: record.spki,
        }))
    }

    fn lock(&self) -> Result<MutexGuard<'_, ()>, EnrollmentError> {
        self.operation.try_lock().map_err(|error| match error {
            TryLockError::WouldBlock => EnrollmentError::Busy,
            TryLockError::Poisoned(_) => EnrollmentError::NativeFailure,
        })
    }

    fn load(&self) -> Result<Option<Record>, EnrollmentError> {
        let Some(data) = self.storage.read()? else {
            return Ok(None);
        };
        let record: Record =
            serde_json::from_slice(&data).map_err(|_| EnrollmentError::StorageUnavailable)?;
        if record.version != STATE_VERSION {
            return Err(EnrollmentError::StorageUnavailable);
        }
        Ok(Some(record))
    }

    fn save(&self, record: &Record) -> Result<(), EnrollmentError> {
        let data = serde_json::to_vec(record).map_err(|_| EnrollmentError::StorageUnavailable)?;
        self.storage.write(data)
    }
}

impl Record {
    fn status(&self) -> IdentityStatus {
        let leaf = self.chain.as_ref().and_then(|chain| chain.first());
        IdentityStatus {
            phase: if leaf.is_some() {
                IdentityPhase::Ready
            } else {
                IdentityPhase::CsrReady
            },
            common_name: Some(self.common_name.clone()),
            algorithm: Some(self.algorithm),
            key_security: Some(self.key_security),
            not_after: leaf.and_then(|der| not_after_millis(der)),
            // Only `adopt` saves a certificate without a request.
            adopted: leaf.is_some() && self.csr.is_empty(),
        }
    }

    fn validate(&self, chain: &[CertificateDer<'_>]) -> Result<Vec<Vec<u8>>, EnrollmentError> {
        validate_identity(
            chain,
            &CertificateDer::from(self.root.as_slice()),
            &self.common_name,
            &self.spki,
            SystemTime::now(),
        )
    }
}

/// True when the body is a JSON object that has each expected text value.
#[uniffi::export]
pub fn confirm_probe(expect: HashMap<String, String>, body: Vec<u8>) -> bool {
    body.len() <= 4096
        && serde_json::from_slice::<HashMap<String, serde_json::Value>>(&body).is_ok_and(|reply| {
            expect
                .iter()
                .all(|(key, value)| reply.get(key).and_then(|found| found.as_str()) == Some(value))
        })
}
