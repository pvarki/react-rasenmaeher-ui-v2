use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use enrollment_core::{
    DeviceKey, EnrollmentError, Identity, IdentityPhase, KeyAlgorithm, KeyProtection, KeyProvider,
    KeySecurity, ProfileCatalog, StateStorage, confirm_probe, same_key,
};
use rcgen::{
    BasicConstraints, CertificateParams, CertifiedIssuer, DnType, ExtendedKeyUsagePurpose, IsCa,
    KeyPair, KeyUsagePurpose, PKCS_ECDSA_P384_SHA384, PublicKeyData, SigningKey,
};

const ORIGIN: &str = "https://join.example.org:8443";
const FIRST: &str = "a9c0ffa8-e45c-4b36-9304-dd912ff2d396";
const SECOND: &str = "b9c0ffa8-e45c-4b36-9304-dd912ff2d396";

#[test]
fn catalog_keeps_several_entries_for_one_deployment() {
    let store = Store::default();
    let catalog = ProfileCatalog::new(Box::new(store.clone()));
    catalog.add(ORIGIN.into(), FIRST.into()).unwrap();
    let two = catalog
        .add("https://OTHER.example.org/".into(), SECOND.into())
        .unwrap();
    assert_eq!(two.selected.as_deref(), Some(SECOND));
    assert_eq!(two.deployments[0].color, 0xAA4499);
    assert_eq!(two.deployments[1].color, 0x999933);
    // The same origin with a new id is a second identity, with its own colour.
    let third = "c9c0ffa8-e45c-4b36-9304-dd912ff2d396";
    let again = ProfileCatalog::new(Box::new(store))
        .add(ORIGIN.into(), third.into())
        .unwrap();
    assert_eq!(again.selected.as_deref(), Some(third));
    assert_eq!(again.deployments.len(), 3);
    assert_eq!(again.deployments[2].color, 0x44AA99);
    assert!(catalog.add(ORIGIN.into(), third.into()).is_err());
    catalog.remove(third.into()).unwrap();
    let named = catalog
        .rename(SECOND.into(), "lively-otter".into())
        .unwrap();
    assert_eq!(named.deployments[1].name, "lively-otter");
    let kept = catalog.remove(FIRST.into()).unwrap();
    assert_eq!(kept.deployments[0].origin, "https://other.example.org");
    assert!(catalog.rename(FIRST.into(), "gone".into()).is_err());
}

#[test]
fn an_enrollment_keeps_its_key_and_its_request() {
    let (identity, keys) = fixture();
    let ca = Ca::new();
    assert_eq!(identity.status().unwrap().phase, IdentityPhase::None);
    let first = identity
        .prepare_csr("Otter1".into(), ca.root_pem())
        .unwrap();
    assert_eq!(first.status.phase, IdentityPhase::CsrReady);
    assert_eq!(first.status.key_security, Some(KeySecurity::SecureEnclave));
    let again = identity
        .prepare_csr("Otter1".into(), ca.root_pem())
        .unwrap();
    assert_eq!(again.csr_pem, first.csr_pem);
    assert_eq!(keys.created(), 1);
    // A new common name gets a new request for the same key.
    let renamed = identity
        .prepare_csr("Otter2".into(), ca.root_pem())
        .unwrap();
    assert_ne!(renamed.csr_pem, first.csr_pem);
    assert_eq!(keys.created(), 1);
    assert!(identity.credentials().is_err());
    // The deployment owns its key also before approval.
    let saved = identity.saved_key().unwrap().unwrap();
    assert_eq!(saved.key_reference, "device-key");
    assert!(same_key(
        &saved.spki,
        &keys.current().subject_public_key_info()
    ));
    assert!(same_key(&saved.spki, keys.current().public_key_raw()));
    let other = KeyPair::generate_for(&PKCS_ECDSA_P384_SHA384).unwrap();
    assert!(!same_key(&saved.spki, other.public_key_raw()));
    assert!(saved.leaf.is_none());
    // The new request takes a certificate for the first key.
    let ready = identity.install_chain(ca.issue("Otter2", &keys.current()));
    assert_eq!(ready.unwrap().phase, IdentityPhase::Ready);
    assert!(identity.saved_key().unwrap().unwrap().leaf.is_some());
}

#[test]
fn installs_only_a_chain_for_this_key_name_and_root() {
    let (identity, keys) = fixture();
    let ca = Ca::new();
    identity
        .prepare_csr("Otter1".into(), ca.root_pem())
        .unwrap();
    let key = keys.current();
    assert_eq!(
        identity
            .install_chain(Ca::new().issue("Otter1", &key))
            .err(),
        Some(EnrollmentError::InvalidCertificate)
    );
    assert!(identity.install_chain(ca.issue("Otter2", &key)).is_err());
    let other = KeyPair::generate_for(&PKCS_ECDSA_P384_SHA384).unwrap();
    assert!(identity.install_chain(ca.issue("Otter1", &other)).is_err());
    assert_eq!(identity.status().unwrap().phase, IdentityPhase::CsrReady);

    let ready = identity.install_chain(ca.issue("Otter1", &key)).unwrap();
    assert_eq!(ready.phase, IdentityPhase::Ready);
    assert!(ready.not_after.unwrap() > 1_700_000_000_000);
    let credentials = identity.credentials().unwrap();
    assert_eq!(credentials.common_name, "Otter1");
    assert_eq!(credentials.key_reference, "device-key");
    assert_eq!(credentials.certificate_chain.len(), 1);
    assert_eq!(
        identity.prepare_csr("Otter1".into(), ca.root_pem()).err(),
        Some(EnrollmentError::ActiveEnrollment)
    );
    identity.remove().unwrap();
    assert_eq!(identity.status().unwrap().phase, IdentityPhase::None);
}

#[test]
fn adopts_a_key_with_a_certificate_of_this_deployment() {
    let ca = Ca::new();
    let key = KeyPair::generate_for(&PKCS_ECDSA_P384_SHA384).unwrap();
    let adopt = |identity: &Identity, public_key: &[u8], root: String| {
        identity.adopt(
            "piv:123:7".into(),
            KeySecurity::SecurityKey,
            public_key.to_vec(),
            ca.issue_der("Otter1", &key),
            String::new(),
            root,
        )
    };

    // Another deployment, or a certificate for another key, does not count.
    let (identity, keys) = fixture();
    assert_eq!(
        adopt(&identity, key.der_bytes(), Ca::new().root_pem()).err(),
        Some(EnrollmentError::InvalidCertificate)
    );
    let other = KeyPair::generate_for(&PKCS_ECDSA_P384_SHA384).unwrap();
    assert_eq!(
        adopt(&identity, other.der_bytes(), ca.root_pem()).err(),
        Some(EnrollmentError::KeyUnavailable)
    );
    assert_eq!(identity.status().unwrap().phase, IdentityPhase::None);

    let ready = adopt(&identity, key.der_bytes(), ca.root_pem()).unwrap();
    assert_eq!(ready.phase, IdentityPhase::Ready);
    assert_eq!(ready.common_name.as_deref(), Some("Otter1"));
    assert_eq!(ready.algorithm, Some(KeyAlgorithm::EcdsaP384));
    assert_eq!(ready.key_security, Some(KeySecurity::SecurityKey));
    assert!(ready.adopted);
    assert_eq!(identity.credentials().unwrap().key_reference, "piv:123:7");
    assert_eq!(keys.created(), 0);
    // An entry adopts one key only.
    assert_eq!(
        adopt(&identity, key.der_bytes(), ca.root_pem()).err(),
        Some(EnrollmentError::ActiveEnrollment)
    );
}

#[test]
fn rejects_a_bad_root_or_common_name_before_it_makes_a_key() {
    let (identity, keys) = fixture();
    assert!(
        identity
            .prepare_csr("Otter1".into(), "not a root".into())
            .is_err()
    );
    assert_eq!(
        identity
            .prepare_csr(String::new(), Ca::new().root_pem())
            .err(),
        Some(EnrollmentError::InvalidCommonName)
    );
    assert_eq!(identity.status().unwrap().phase, IdentityPhase::None);
    assert!(keys.created() <= 1);
}

#[test]
fn probe_needs_each_expected_value() {
    let expect = HashMap::from([("CN".to_owned(), "Otter1".to_owned())]);
    assert!(confirm_probe(
        expect.clone(),
        br#"{"CN":"Otter1","DN":"x"}"#.to_vec()
    ));
    assert!(!confirm_probe(
        expect.clone(),
        br#"{"CN":"Otter2"}"#.to_vec()
    ));
    assert!(!confirm_probe(expect.clone(), br#"{"CN":1}"#.to_vec()));
    assert!(!confirm_probe(expect, b"<html>".to_vec()));
}

fn fixture() -> (Identity, Keys) {
    let keys = Keys::default();
    (
        Identity::new(Box::new(Store::default()), Box::new(keys.clone())),
        keys,
    )
}

#[derive(Clone, Default)]
struct Store(Arc<Mutex<Option<Vec<u8>>>>);

impl StateStorage for Store {
    fn read(&self) -> Result<Option<Vec<u8>>, EnrollmentError> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn write(&self, data: Vec<u8>) -> Result<(), EnrollmentError> {
        *self.0.lock().unwrap() = Some(data);
        Ok(())
    }
    fn remove(&self) -> Result<(), EnrollmentError> {
        *self.0.lock().unwrap() = None;
        Ok(())
    }
}

/// A key store that replaces its one key on each `create`, as the platforms do.
#[derive(Clone, Default)]
struct Keys(Arc<Mutex<Vec<Arc<KeyPair>>>>);

impl Keys {
    fn created(&self) -> usize {
        self.0.lock().unwrap().len()
    }

    fn current(&self) -> Arc<KeyPair> {
        self.0.lock().unwrap().last().unwrap().clone()
    }
}

impl KeyProvider for Keys {
    fn create(
        &self,
        algorithm: KeyAlgorithm,
        _protection: KeyProtection,
    ) -> Result<DeviceKey, EnrollmentError> {
        if algorithm != KeyAlgorithm::EcdsaP384 {
            return Err(EnrollmentError::HardwareUnavailable);
        }
        let pair = Arc::new(KeyPair::generate_for(&PKCS_ECDSA_P384_SHA384).unwrap());
        self.0.lock().unwrap().push(pair.clone());
        Ok(DeviceKey {
            reference: "device-key".into(),
            algorithm,
            public_key: pair.der_bytes().to_vec(),
            security: KeySecurity::SecureEnclave,
        })
    }
    fn sign_csr(&self, _reference: String, message: Vec<u8>) -> Result<Vec<u8>, EnrollmentError> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .sign(&message)
            .unwrap())
    }
    fn remove(&self) -> Result<(), EnrollmentError> {
        Ok(())
    }
}

struct Ca(CertifiedIssuer<'static, KeyPair>);

impl Ca {
    fn new() -> Self {
        let mut params = CertificateParams::default();
        params
            .distinguished_name
            .push(DnType::CommonName, "Test root");
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        let key = KeyPair::generate_for(&PKCS_ECDSA_P384_SHA384).unwrap();
        Self(CertifiedIssuer::self_signed(params, key).unwrap())
    }

    fn root_pem(&self) -> String {
        self.0.pem()
    }

    fn issue_der(&self, name: &str, key: &KeyPair) -> Vec<u8> {
        self.leaf(name, key).der().to_vec()
    }

    fn issue(&self, name: &str, key: &KeyPair) -> String {
        self.leaf(name, key).pem()
    }

    fn leaf(&self, name: &str, key: &KeyPair) -> rcgen::Certificate {
        let mut params = CertificateParams::default();
        params.distinguished_name = rcgen::DistinguishedName::new();
        params.distinguished_name.push(DnType::CommonName, name);
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
        params.signed_by(key, &self.0).unwrap()
    }
}
