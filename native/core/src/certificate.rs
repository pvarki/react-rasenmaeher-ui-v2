use std::time::SystemTime;

use rcgen::{
    CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, KeyUsagePurpose,
    PKCS_ECDSA_P384_SHA384, PKCS_RSA_SHA384, PublicKeyData, SigningKey,
};
use ring::signature::{
    ECDSA_P384_SHA384_ASN1, RSA_PKCS1_2048_8192_SHA384, UnparsedPublicKey, VerificationAlgorithm,
};
use rustls_pki_types::{CertificateDer, UnixTime, pem::PemObject};
use webpki::{ALL_VERIFICATION_ALGS, EndEntityCert, KeyUsage, anchor_from_trusted_cert};
use x509_parser::{
    certificate::X509Certificate, oid_registry::OID_X509_COMMON_NAME, prelude::FromDer,
    public_key::PublicKey, x509::SubjectPublicKeyInfo,
};

use crate::EnrollmentError;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize, uniffi::Enum)]
pub enum KeySecurity {
    SecureEnclave,
    /// An external security key, such as a YubiKey with PIV.
    SecurityKey,
    Tee,
    StrongBox,
    Unverified,
    Software,
}

impl KeySecurity {
    fn protection(self) -> Option<KeyProtection> {
        match self {
            Self::SecureEnclave | Self::StrongBox | Self::SecurityKey => {
                Some(KeyProtection::SecureElement)
            }
            Self::Tee => Some(KeyProtection::Tee),
            Self::Software => Some(KeyProtection::Software),
            Self::Unverified => None,
        }
    }
}

/// Signature algorithm of a device key. P-256 is not offered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, uniffi::Enum)]
pub enum KeyAlgorithm {
    Rsa4096,
    EcdsaP384,
    /// Only with hardware protection. Some TPMs offer no larger RSA key.
    Rsa2048,
}

/// Where the platform keeps the private key, strongest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, uniffi::Enum)]
pub enum KeyProtection {
    /// A dedicated security chip, such as StrongBox, the Secure Enclave or an
    /// external security key.
    SecureElement,
    /// A trusted execution environment on the main processor.
    Tee,
    /// Operating system key storage without hardware isolation.
    Software,
}

/// Key choices in order of preference. P-384 comes before RSA-4096, and RSA-4096
/// before RSA-2048: a security key or a TPM signs much faster with P-384, and each
/// new TLS connection needs a signature. For each algorithm, a security chip comes
/// before a TEE.
/// Any hardware key comes before a software key: deployments are short-lived,
/// so a hardware RSA-2048 key is stronger in practice than an exportable one.
/// RSA-2048 is never a software key.
pub const KEY_PREFERENCE: [(KeyAlgorithm, KeyProtection); 8] = [
    (KeyAlgorithm::EcdsaP384, KeyProtection::SecureElement),
    (KeyAlgorithm::EcdsaP384, KeyProtection::Tee),
    (KeyAlgorithm::Rsa4096, KeyProtection::SecureElement),
    (KeyAlgorithm::Rsa4096, KeyProtection::Tee),
    (KeyAlgorithm::Rsa2048, KeyProtection::SecureElement),
    (KeyAlgorithm::Rsa2048, KeyProtection::Tee),
    (KeyAlgorithm::EcdsaP384, KeyProtection::Software),
    (KeyAlgorithm::Rsa4096, KeyProtection::Software),
];

#[derive(uniffi::Record)]
pub struct DeviceKey {
    pub reference: String,
    pub algorithm: KeyAlgorithm,
    /// A SubjectPublicKeyInfo, an uncompressed EC point or a PKCS#1 RSAPublicKey, in DER.
    pub public_key: Vec<u8>,
    pub security: KeySecurity,
}

#[uniffi::export(callback_interface)]
pub trait KeyProvider: Send + Sync {
    /// Replace the profile key with a new key. Return `HardwareUnavailable` if the
    /// platform cannot create `algorithm` with `protection`.
    fn create(
        &self,
        algorithm: KeyAlgorithm,
        protection: KeyProtection,
    ) -> Result<DeviceKey, EnrollmentError>;
    /// Sign the original PKCS#10 message with SHA-384. Return an ASN.1 DER ECDSA
    /// signature or an RSA PKCS#1 v1.5 signature.
    fn sign_csr(&self, reference: String, message: Vec<u8>) -> Result<Vec<u8>, EnrollmentError>;
    /// Remove the app-private key for the single local profile.
    fn remove(&self) -> Result<(), EnrollmentError>;
}

impl From<uniffi::UnexpectedUniFFICallbackError> for EnrollmentError {
    fn from(_: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::NativeFailure
    }
}

/// Create the first key in `KEY_PREFERENCE` that the platform supports. A key
/// with another algorithm or weaker protection than requested does not count.
pub fn strongest_key(provider: &dyn KeyProvider) -> Result<DeviceKey, EnrollmentError> {
    for (algorithm, protection) in KEY_PREFERENCE {
        match provider.create(algorithm, protection) {
            Ok(key)
                if key.algorithm == algorithm
                    && key
                        .security
                        .protection()
                        .is_some_and(|actual| actual <= protection) =>
            {
                return Ok(key);
            }
            Ok(_) | Err(EnrollmentError::HardwareUnavailable) => {}
            Err(error) => return Err(error),
        }
    }
    provider.remove()?;
    Err(EnrollmentError::HardwareUnavailable)
}

pub struct Csr {
    pub pem: String,
    pub spki: Vec<u8>,
}

/// The caller gives the common name. The deployment decides which names it accepts.
pub fn create_csr(
    common_name: &str,
    key: &DeviceKey,
    provider: &dyn KeyProvider,
) -> Result<Csr, EnrollmentError> {
    if common_name.is_empty() || common_name.len() > 64 || common_name.chars().any(char::is_control)
    {
        return Err(EnrollmentError::InvalidCommonName);
    }
    if key.security == KeySecurity::Unverified {
        return Err(EnrollmentError::HardwareUnavailable);
    }
    let public_key = raw_public_key(&key.public_key);
    let signer = DeviceSigner {
        key,
        public_key: &public_key,
        provider,
    };
    let spki = signer.subject_public_key_info();
    if key.reference.is_empty() || !has_algorithm(&spki, key.algorithm) {
        return Err(EnrollmentError::KeyUnavailable);
    }
    let mut params = CertificateParams::default();
    params.distinguished_name = DistinguishedName::new();
    params
        .distinguished_name
        .push(DnType::CommonName, common_name);
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];

    let pem = params
        .serialize_request(&signer)
        .and_then(|request| request.pem())
        .map_err(|_| EnrollmentError::KeyUnavailable)?;
    Ok(Csr { pem, spki })
}

/// The key bits of a SubjectPublicKeyInfo, or the input if it is already raw.
fn raw_public_key(encoded: &[u8]) -> Vec<u8> {
    match SubjectPublicKeyInfo::from_der(encoded) {
        Ok(([], info)) => info.subject_public_key.data.to_vec(),
        _ => encoded.to_vec(),
    }
}

/// Whether two public keys are the same key. Each is an SPKI or a raw key.
pub fn same_key(first: &[u8], second: &[u8]) -> bool {
    raw_public_key(first) == raw_public_key(second)
}

fn has_algorithm(spki: &[u8], algorithm: KeyAlgorithm) -> bool {
    let Ok((rest, info)) = SubjectPublicKeyInfo::from_der(spki) else {
        return false;
    };
    rest.is_empty()
        && match (algorithm, info.parsed()) {
            (KeyAlgorithm::Rsa4096, Ok(PublicKey::RSA(rsa))) => {
                rsa.key_size() == 4096 && rsa.exponent == [1, 0, 1]
            }
            (KeyAlgorithm::Rsa2048, Ok(PublicKey::RSA(rsa))) => {
                rsa.key_size() == 2048 && rsa.exponent == [1, 0, 1]
            }
            (KeyAlgorithm::EcdsaP384, Ok(PublicKey::EC(point))) => point.key_size() == 384,
            _ => false,
        }
}

struct DeviceSigner<'a> {
    key: &'a DeviceKey,
    public_key: &'a [u8],
    provider: &'a dyn KeyProvider,
}

impl PublicKeyData for DeviceSigner<'_> {
    fn der_bytes(&self) -> &[u8] {
        self.public_key
    }

    fn algorithm(&self) -> &'static rcgen::SignatureAlgorithm {
        match self.key.algorithm {
            KeyAlgorithm::Rsa4096 | KeyAlgorithm::Rsa2048 => &PKCS_RSA_SHA384,
            KeyAlgorithm::EcdsaP384 => &PKCS_ECDSA_P384_SHA384,
        }
    }
}

impl SigningKey for DeviceSigner<'_> {
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, rcgen::Error> {
        let signature = self
            .provider
            .sign_csr(self.key.reference.clone(), message.to_vec())
            .map_err(|_| rcgen::Error::RemoteKeyError)?;
        let verification: &'static dyn VerificationAlgorithm = match self.key.algorithm {
            KeyAlgorithm::Rsa4096 | KeyAlgorithm::Rsa2048 => &RSA_PKCS1_2048_8192_SHA384,
            KeyAlgorithm::EcdsaP384 => &ECDSA_P384_SHA384_ASN1,
        };
        UnparsedPublicKey::new(verification, self.der_bytes())
            .verify(message, &signature)
            .map_err(|_| rcgen::Error::RemoteKeyError)?;
        Ok(signature)
    }
}

pub fn validate_identity(
    pem: &[u8],
    trust_pem: &[u8],
    common_name: &str,
    expected_spki: &[u8],
    now: SystemTime,
) -> Result<Vec<Vec<u8>>, EnrollmentError> {
    let root = trusted_root(trust_pem)?;
    let chain = certificates(pem)?;
    validate_identity_der(&chain, &root, common_name, expected_spki, now)
}

pub(crate) fn validate_identity_der(
    chain: &[CertificateDer<'_>],
    root: &CertificateDer<'_>,
    common_name: &str,
    expected_spki: &[u8],
    now: SystemTime,
) -> Result<Vec<Vec<u8>>, EnrollmentError> {
    let invalid = EnrollmentError::InvalidCertificate;
    let anchors = [anchor_from_trusted_cert(root).map_err(|_| invalid)?];
    let (leaf, intermediates) = chain.split_first().ok_or(invalid)?;
    let cert = x509(leaf)?;

    let mut subject = cert.subject().iter_attributes();
    let name = subject.next().ok_or(invalid)?;
    if name.attr_type() != &OID_X509_COMMON_NAME
        || name.as_str().ok() != Some(common_name)
        || subject.next().is_some()
        || cert.public_key().raw != expected_spki
        || cert.is_ca()
    {
        return Err(invalid);
    }
    let usage = cert.key_usage().ok().flatten().ok_or(invalid)?.value;
    let purposes = cert
        .extended_key_usage()
        .ok()
        .flatten()
        .ok_or(invalid)?
        .value;
    if !usage.digital_signature()
        || usage.key_cert_sign()
        || usage.crl_sign()
        || !purposes.client_auth
    {
        return Err(invalid);
    }

    let time = UnixTime::since_unix_epoch(
        now.duration_since(SystemTime::UNIX_EPOCH)
            .map_err(|_| invalid)?,
    );
    let end_entity = EndEntityCert::try_from(leaf).map_err(|_| invalid)?;
    let path = end_entity
        .verify_for_usage(
            ALL_VERIFICATION_ALGS,
            &anchors,
            intermediates,
            time,
            KeyUsage::client_auth(),
            None,
            None,
        )
        .map_err(|_| invalid)?;

    Ok(std::iter::once(leaf.to_vec())
        .chain(
            path.intermediate_certificates()
                .map(|cert| cert.der().to_vec()),
        )
        .collect())
}

/// End of the validity of a certificate in milliseconds since the Unix epoch.
pub fn not_after_millis(der: &[u8]) -> Option<u64> {
    let seconds = x509(der).ok()?.validity().not_after.timestamp();
    u64::try_from(seconds).ok()?.checked_mul(1000)
}

pub(crate) fn trusted_root(pem: &[u8]) -> Result<CertificateDer<'static>, EnrollmentError> {
    let invalid = EnrollmentError::InvalidCertificate;
    let [root] = certificates(pem)?.try_into().map_err(|_| invalid)?;
    let cert = x509(&root)?;
    if !cert.is_ca() || cert.subject() != cert.issuer() || cert.verify_signature(None).is_err() {
        return Err(invalid);
    }
    Ok(root)
}

pub(crate) fn certificates(pem: &[u8]) -> Result<Vec<CertificateDer<'static>>, EnrollmentError> {
    CertificateDer::pem_slice_iter(pem)
        .collect::<Result<_, _>>()
        .map_err(|_| EnrollmentError::InvalidCertificate)
}

#[uniffi::export]
pub fn client_certificate_issuer_names(
    chain: Vec<Vec<u8>>,
) -> Result<Vec<Vec<u8>>, EnrollmentError> {
    chain
        .iter()
        .map(|der| Ok(x509(der)?.issuer().as_raw().to_vec()))
        .collect()
}

/// The common name, the SPKI and the algorithm of a leaf certificate for
/// `public_key`, an SPKI or a raw key as [`DeviceKey`] has it.
pub(crate) fn leaf_key(
    leaf: &[u8],
    public_key: &[u8],
) -> Result<(String, Vec<u8>, KeyAlgorithm), EnrollmentError> {
    let invalid = EnrollmentError::InvalidCertificate;
    let cert = x509(leaf)?;
    let spki = cert.public_key().raw.to_vec();
    if !same_key(&spki, public_key) {
        return Err(EnrollmentError::KeyUnavailable);
    }
    let name = cert
        .subject()
        .iter_common_name()
        .next()
        .and_then(|name| name.as_str().ok())
        .ok_or(invalid)?
        .to_owned();
    let algorithm = [
        KeyAlgorithm::EcdsaP384,
        KeyAlgorithm::Rsa4096,
        KeyAlgorithm::Rsa2048,
    ]
    .into_iter()
    .find(|algorithm| has_algorithm(&spki, *algorithm))
    .ok_or(invalid)?;
    Ok((name, spki, algorithm))
}

fn x509(der: &[u8]) -> Result<X509Certificate<'_>, EnrollmentError> {
    let (tail, cert) =
        X509Certificate::from_der(der).map_err(|_| EnrollmentError::InvalidCertificate)?;
    if tail.is_empty() {
        Ok(cert)
    } else {
        Err(EnrollmentError::InvalidCertificate)
    }
}
