use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::SystemTime;

use enrollment_core::{
    DeviceKey, EnrollmentError, KeyAlgorithm, KeyProtection, KeyProvider, KeySecurity,
    client_certificate_issuer_names, create_csr, strongest_key, validate_identity,
};
use rcgen::{
    BasicConstraints, CertificateParams, CertifiedIssuer, DnType, ExtendedKeyUsagePurpose, IsCa,
    KeyPair, KeyUsagePurpose, PKCS_ECDSA_P384_SHA384, PKCS_RSA_SHA384, PublicKeyData, SigningKey,
};

struct TestKey {
    pair: KeyPair,
    algorithm: KeyAlgorithm,
}

impl TestKey {
    fn p384() -> Self {
        Self {
            pair: KeyPair::generate_for(&PKCS_ECDSA_P384_SHA384).unwrap(),
            algorithm: KeyAlgorithm::EcdsaP384,
        }
    }

    /// An RSA key from openssl, which ring cannot generate. It claims to be RSA-4096.
    fn rsa(bits: u32) -> Self {
        let output = Command::new("openssl")
            .args(["genpkey", "-algorithm", "RSA", "-pkeyopt"])
            .arg(format!("rsa_keygen_bits:{bits}"))
            .output()
            .unwrap();
        assert!(output.status.success());
        let pem = String::from_utf8(output.stdout).unwrap();
        Self {
            pair: KeyPair::from_pem_and_sign_algo(&pem, &PKCS_RSA_SHA384).unwrap(),
            algorithm: KeyAlgorithm::Rsa4096,
        }
    }

    fn key(&self) -> DeviceKey {
        DeviceKey {
            reference: "fixture".into(),
            algorithm: self.algorithm,
            public_key: self.pair.der_bytes().to_vec(),
            security: KeySecurity::Tee,
        }
    }
}

impl KeyProvider for TestKey {
    fn create(
        &self,
        algorithm: KeyAlgorithm,
        _protection: KeyProtection,
    ) -> Result<DeviceKey, EnrollmentError> {
        if algorithm == self.algorithm {
            Ok(self.key())
        } else {
            Err(EnrollmentError::HardwareUnavailable)
        }
    }

    fn sign_csr(&self, reference: String, message: Vec<u8>) -> Result<Vec<u8>, EnrollmentError> {
        assert_eq!(reference, "fixture");
        Ok(self.pair.sign(&message).unwrap())
    }

    fn remove(&self) -> Result<(), EnrollmentError> {
        Ok(())
    }
}

#[test]
fn openssl_verifies_the_external_signature_and_exact_subject() {
    for signer in [TestKey::p384(), TestKey::rsa(4096)] {
        let csr = create_csr("Otter1", &signer.key(), &signer).unwrap();

        let mut openssl = Command::new("openssl")
            .args([
                "req", "-verify", "-noout", "-subject", "-nameopt", "RFC2253", "-text",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        openssl
            .stdin
            .take()
            .unwrap()
            .write_all(csr.pem.as_bytes())
            .unwrap();
        let result = openssl.wait_with_output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let output = String::from_utf8(result.stdout).unwrap();
        assert!(
            output.contains("verify OK")
                || String::from_utf8_lossy(&result.stderr).contains("verify OK")
        );
        assert!(
            output
                .lines()
                .any(|line| line.starts_with("subject=") && line.ends_with("CN=Otter1"))
        );
        assert!(output.contains("TLS Web Client Authentication"));
        assert!(output.contains("Digital Signature"));
        assert_eq!(csr.spki, signer.pair.subject_public_key_info());
    }
}

#[test]
fn accepts_a_software_key_given_as_a_subject_public_key_info() {
    let signer = TestKey::p384();
    let mut key = signer.key();
    key.security = KeySecurity::Software;
    key.public_key = signer.pair.subject_public_key_info();

    let csr = create_csr("Otter1", &key, &signer).unwrap();
    assert_eq!(csr.spki, signer.pair.subject_public_key_info());
}

#[test]
fn rejects_unverified_keys_before_signing() {
    let signer = TestKey::p384();
    let mut key = signer.key();
    key.security = KeySecurity::Unverified;
    assert!(matches!(
        create_csr("Otter1", &key, &signer),
        Err(EnrollmentError::HardwareUnavailable)
    ));

    key.security = KeySecurity::Tee;
    key.public_key = TestKey::p384().pair.der_bytes().to_vec();
    assert!(matches!(
        create_csr("Otter1", &key, &signer),
        Err(EnrollmentError::KeyUnavailable)
    ));
}

#[test]
fn rejects_p256_and_short_rsa_keys() {
    let p256 = TestKey {
        pair: KeyPair::generate().unwrap(),
        algorithm: KeyAlgorithm::EcdsaP384,
    };
    for signer in [p256, TestKey::rsa(2048)] {
        assert!(matches!(
            create_csr("Otter1", &signer.key(), &signer),
            Err(EnrollmentError::KeyUnavailable)
        ));
    }
}

/// A platform that offers some algorithm and protection pairs.
struct Platform {
    offers: Vec<(KeyAlgorithm, KeyProtection, KeySecurity)>,
    attempts: Mutex<Vec<(KeyAlgorithm, KeyProtection)>>,
}

impl KeyProvider for Platform {
    fn create(
        &self,
        algorithm: KeyAlgorithm,
        protection: KeyProtection,
    ) -> Result<DeviceKey, EnrollmentError> {
        self.attempts.lock().unwrap().push((algorithm, protection));
        self.offers
            .iter()
            .find(|offer| offer.0 == algorithm && offer.1 == protection)
            .map(|offer| DeviceKey {
                reference: "key".into(),
                algorithm,
                public_key: Vec::new(),
                security: offer.2,
            })
            .ok_or(EnrollmentError::HardwareUnavailable)
    }

    fn sign_csr(&self, _: String, _: Vec<u8>) -> Result<Vec<u8>, EnrollmentError> {
        unreachable!()
    }

    fn remove(&self) -> Result<(), EnrollmentError> {
        Ok(())
    }
}

#[test]
fn picks_the_strongest_key_that_each_platform_offers() {
    use KeyAlgorithm::{EcdsaP384, Rsa2048, Rsa4096};
    use KeyProtection::{SecureElement, Software, Tee};
    let platform = |offers: &[(KeyAlgorithm, KeyProtection, KeySecurity)]| Platform {
        offers: offers.to_vec(),
        attempts: Mutex::default(),
    };
    let chosen =
        |platform: &Platform| strongest_key(platform).map(|key| (key.algorithm, key.security));

    // StrongBox has neither algorithm, so Android uses P-384 in the TEE.
    let android = platform(&[
        (Rsa4096, Tee, KeySecurity::Tee),
        (EcdsaP384, Tee, KeySecurity::Tee),
    ]);
    assert_eq!(chosen(&android).unwrap(), (EcdsaP384, KeySecurity::Tee));

    // A Secure Enclave key beats a software RSA key.
    let iphone = platform(&[
        (EcdsaP384, SecureElement, KeySecurity::SecureEnclave),
        (Rsa4096, Software, KeySecurity::Software),
    ]);
    assert_eq!(
        chosen(&iphone).unwrap(),
        (EcdsaP384, KeySecurity::SecureEnclave)
    );
    assert_eq!(
        *iphone.attempts.lock().unwrap(),
        [(EcdsaP384, SecureElement)]
    );

    // A software key returned for a TEE request does not count as a TEE key.
    let downgrading = platform(&[
        (Rsa4096, Tee, KeySecurity::Software),
        (Rsa4096, Software, KeySecurity::Software),
    ]);
    assert_eq!(
        chosen(&downgrading).unwrap(),
        (Rsa4096, KeySecurity::Software)
    );

    // A TPM with only RSA-2048 beats software RSA-4096.
    let tpm = platform(&[
        (Rsa2048, Tee, KeySecurity::Tee),
        (Rsa4096, Software, KeySecurity::Software),
    ]);
    assert_eq!(chosen(&tpm).unwrap(), (Rsa2048, KeySecurity::Tee));

    // RSA-2048 is never a software key.
    let software = platform(&[
        (Rsa2048, Software, KeySecurity::Software),
        (EcdsaP384, Software, KeySecurity::Software),
    ]);
    assert_eq!(
        chosen(&software).unwrap(),
        (EcdsaP384, KeySecurity::Software)
    );
    assert!(
        !software
            .attempts
            .lock()
            .unwrap()
            .contains(&(Rsa2048, Software))
    );

    assert!(matches!(
        chosen(&platform(&[])),
        Err(EnrollmentError::HardwareUnavailable)
    ));
}

/// A security key whose user cancels the PIN dialog or types a wrong PIN.
struct RefusedPin(Mutex<u32>);

impl KeyProvider for RefusedPin {
    fn create(&self, _: KeyAlgorithm, _: KeyProtection) -> Result<DeviceKey, EnrollmentError> {
        *self.0.lock().unwrap() += 1;
        Err(EnrollmentError::KeyUnavailable)
    }

    fn sign_csr(&self, _: String, _: Vec<u8>) -> Result<Vec<u8>, EnrollmentError> {
        unreachable!()
    }

    fn remove(&self) -> Result<(), EnrollmentError> {
        Ok(())
    }
}

#[test]
fn a_refused_pin_stops_the_key_search() {
    // Each new try would ask for the PIN again and use one PIN retry of the card.
    let card = RefusedPin(Mutex::default());
    assert!(matches!(
        strongest_key(&card),
        Err(EnrollmentError::KeyUnavailable)
    ));
    assert_eq!(*card.0.lock().unwrap(), 1);
}

#[test]
fn validates_the_full_path_and_returns_only_its_leaf_and_intermediates() {
    let root =
        CertifiedIssuer::self_signed(ca("Fixture root"), KeyPair::generate().unwrap()).unwrap();
    let subca = CertifiedIssuer::signed_by(
        ca("Fixture intermediate"),
        KeyPair::generate().unwrap(),
        &root,
    )
    .unwrap();
    let unrelated =
        CertifiedIssuer::self_signed(ca("Unrelated root"), KeyPair::generate().unwrap()).unwrap();
    let signer = KeyPair::generate().unwrap();
    let spki = signer.subject_public_key_info();
    let leaf = client("Otter1").signed_by(&signer, &subca).unwrap();
    let chain = format!(
        "{}{}{}{}",
        leaf.pem(),
        unrelated.pem(),
        root.pem(),
        subca.pem()
    );
    let now = SystemTime::now();

    assert_eq!(
        validate_identity(
            chain.as_bytes(),
            root.pem().as_bytes(),
            "Otter1",
            &spki,
            now
        )
        .unwrap(),
        vec![leaf.der().to_vec(), subca.der().to_vec()]
    );
    for (bundle, anchor, callsign, public_key) in [
        (chain.clone(), unrelated.pem(), "Otter1", spki.clone()),
        (leaf.pem(), root.pem(), "Otter1", spki.clone()),
        (chain.clone(), root.pem(), "OTTER1", spki.clone()),
        (
            chain,
            root.pem(),
            "Otter1",
            KeyPair::generate().unwrap().subject_public_key_info(),
        ),
    ] {
        assert!(
            validate_identity(
                bundle.as_bytes(),
                anchor.as_bytes(),
                callsign,
                &public_key,
                now
            )
            .is_err()
        );
    }
}

#[test]
fn browser_issuer_names_keep_the_original_der_encoding() {
    let root = CertifiedIssuer::self_signed(ca("MiXEd Ca"), KeyPair::generate().unwrap()).unwrap();
    let signer = KeyPair::generate().unwrap();
    let leaf = client("Otter1").signed_by(&signer, &root).unwrap();
    // SEQUENCE, SET, SEQUENCE, commonName OID, UTF8String("MiXEd Ca").
    let expected = b"\x30\x13\x31\x11\x30\x0f\x06\x03\x55\x04\x03\x0c\x08MiXEd Ca";
    assert_eq!(
        client_certificate_issuer_names(vec![leaf.der().to_vec()]).unwrap(),
        vec![expected.to_vec()]
    );
}

#[test]
fn rejects_a_wrong_purpose_expired_or_additional_subject() {
    let root =
        CertifiedIssuer::self_signed(ca("Fixture root"), KeyPair::generate().unwrap()).unwrap();
    let signer = KeyPair::generate().unwrap();
    let spki = signer.subject_public_key_info();
    let verify = |params: CertificateParams| {
        let leaf = params.signed_by(&signer, &root).unwrap();
        validate_identity(
            leaf.pem().as_bytes(),
            root.pem().as_bytes(),
            "Otter1",
            &spki,
            SystemTime::now(),
        )
    };
    let mut wrong_usage = client("Otter1");
    wrong_usage.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    assert!(verify(wrong_usage).is_err());
    let mut unspecified_usage = client("Otter1");
    unspecified_usage.extended_key_usages.clear();
    assert!(verify(unspecified_usage).is_err());
    let mut expired = client("Otter1");
    expired.not_after = rcgen::date_time_ymd(2020, 1, 1);
    assert!(verify(expired).is_err());
    let mut subject = client("Otter1");
    subject
        .distinguished_name
        .push(DnType::OrganizationName, "Extra");
    assert!(verify(subject).is_err());
}

fn ca(name: &str) -> CertificateParams {
    let mut params = client(name);
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign];
    params.extended_key_usages.clear();
    params
}

fn client(name: &str) -> CertificateParams {
    let mut params = CertificateParams::default();
    params.distinguished_name = rcgen::DistinguishedName::new();
    params.distinguished_name.push(DnType::CommonName, name);
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
    params
}
