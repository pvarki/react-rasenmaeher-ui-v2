//! The PKCS#11 calls that the TPM token and the security keys share.

#[cfg(target_os = "linux")]
use std::fmt::Write as _;

use cryptoki::{
    context::{CInitializeArgs, Pkcs11},
    mechanism::Mechanism,
    object::{Attribute, AttributeType, KeyType, ObjectClass, ObjectHandle},
    session::Session,
};
use enrollment_core::{EnrollmentError, KeyAlgorithm};
#[cfg(target_os = "linux")]
use ring::rand::{SecureRandom, SystemRandom};

use crate::der::{der, der_integer};

/// The DER OID of the P-384 curve.
const P384: [u8; 7] = [0x06, 0x05, 0x2b, 0x81, 0x04, 0x00, 0x22];
/// The DigestInfo prefix of a SHA-384 digest, for RSA PKCS#1 v1.5 signatures.
const SHA384_INFO: [u8; 19] = [
    0x30, 0x41, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x02, 0x05,
    0x00, 0x04, 0x30,
];

pub fn unavailable<T>(_: T) -> EnrollmentError {
    EnrollmentError::HardwareUnavailable
}

#[cfg(target_os = "linux")]
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

#[cfg(target_os = "linux")]
pub fn random(length: usize) -> Result<Vec<u8>, EnrollmentError> {
    let mut bytes = vec![0; length];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| EnrollmentError::NativeFailure)?;
    Ok(bytes)
}

/// Load and initialize a PKCS#11 module.
pub fn load(module: &str) -> Option<Pkcs11> {
    let context = candidates(module)
        .into_iter()
        .find_map(|path| Pkcs11::new(path).ok())?;
    context.initialize(CInitializeArgs::OsThreads).ok()?;
    Some(context)
}

/// The paths where a module can be.
#[cfg(target_os = "linux")]
fn candidates(module: &str) -> Vec<String> {
    // Debian and Ubuntu put tpm2-pkcs11 only in the p11-kit module folder,
    // which is not on the library path.
    let arch = std::env::consts::ARCH;
    vec![
        module.to_owned(),
        format!("/usr/lib/{arch}-linux-gnu/pkcs11/{module}"),
        format!("/usr/lib64/pkcs11/{module}"),
        format!("/usr/lib/pkcs11/{module}"),
    ]
}

/// The paths where a module can be. The Yubico PIV Tool installer puts
/// ykcs11 in its `bin` folder, next to the DLLs that ykcs11 needs. Windows
/// does not look for those DLLs in that folder, so the app first loads the
/// module with that folder in the search path. The second load by the same
/// path then finds the loaded module.
#[cfg(windows)]
fn candidates(module: &str) -> Vec<String> {
    use windows_sys::Win32::System::LibraryLoader::{
        LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW,
    };
    let mut paths: Vec<String> = std::env::var_os("ProgramFiles")
        .map(|folder| {
            std::path::Path::new(&folder)
                .join(r"Yubico\Yubico PIV Tool\bin")
                .join(module)
                .to_string_lossy()
                .into_owned()
        })
        .into_iter()
        .collect();
    for path in &paths {
        let wide = crate::wide(path);
        // The module stays loaded for the life of the app.
        unsafe {
            LoadLibraryExW(
                wide.as_ptr(),
                std::ptr::null_mut(),
                LOAD_WITH_ALTERED_SEARCH_PATH,
            )
        };
    }
    paths.push(module.to_owned());
    paths
}

/// The paths where a module can be: Homebrew on Apple silicon, then the
/// Yubico installer and Homebrew on Intel.
// shortcut: Homebrew libraries belong to the user, bundle ykcs11 in the app
// when the app is signed for distribution.
#[cfg(target_os = "macos")]
fn candidates(module: &str) -> Vec<String> {
    vec![
        format!("/opt/homebrew/lib/{module}"),
        format!("/usr/local/lib/{module}"),
    ]
}

/// The objects that have all these attributes. tpm2-pkcs11 1.9 can return
/// objects that do not match the template, so each one is checked again.
pub fn matching(
    session: &Session,
    template: &[Attribute],
) -> Result<Vec<ObjectHandle>, EnrollmentError> {
    let types: Vec<AttributeType> = template.iter().map(Attribute::attribute_type).collect();
    let objects = session
        .find_objects(template)
        .map_err(|_| EnrollmentError::KeyUnavailable)?;
    Ok(objects
        .into_iter()
        .filter(|object| {
            session
                .get_attributes(*object, &types)
                .is_ok_and(|values| template.iter().all(|wanted| values.contains(wanted)))
        })
        .collect())
}

pub fn find(session: &Session, class: ObjectClass, attribute: Attribute) -> Option<ObjectHandle> {
    matching(session, &[Attribute::Class(class), attribute])
        .ok()?
        .into_iter()
        .next()
}

/// The mechanism and the public and private templates of a new key pair. The
/// common attributes go in both templates.
pub fn key_pair(
    algorithm: KeyAlgorithm,
    common: &[Attribute],
    private: Attribute,
) -> (Mechanism<'static>, Vec<Attribute>, Vec<Attribute>) {
    let (mechanism, mut public) = match algorithm {
        KeyAlgorithm::EcdsaP384 => (
            Mechanism::EccKeyPairGen,
            vec![Attribute::EcParams(P384.to_vec())],
        ),
        KeyAlgorithm::Rsa4096 | KeyAlgorithm::Rsa2048 => (
            Mechanism::RsaPkcsKeyPairGen,
            vec![
                Attribute::ModulusBits(
                    if algorithm == KeyAlgorithm::Rsa4096 {
                        4096
                    } else {
                        2048
                    }
                    .into(),
                ),
                Attribute::PublicExponent(vec![1, 0, 1]),
            ],
        ),
    };
    public.extend_from_slice(common);
    // The token sets the other usage attributes from the key type.
    let mut secret = vec![
        Attribute::Private(true),
        Attribute::Sensitive(true),
        Attribute::Extractable(false),
        private,
    ];
    secret.extend_from_slice(common);
    (mechanism, public, secret)
}

/// A PKCS#1 RSAPublicKey or an uncompressed EC point.
pub fn public_key(session: &Session, id: &[u8]) -> Result<Vec<u8>, EnrollmentError> {
    let key = find(session, ObjectClass::PUBLIC_KEY, Attribute::Id(id.to_vec()))
        .ok_or(EnrollmentError::KeyUnavailable)?;
    let attributes = session
        .get_attributes(
            key,
            &[
                AttributeType::EcPoint,
                AttributeType::Modulus,
                AttributeType::PublicExponent,
            ],
        )
        .map_err(|_| EnrollmentError::KeyUnavailable)?;
    let (mut point, mut modulus, mut exponent) = (None, None, None);
    for attribute in attributes {
        match attribute {
            Attribute::EcPoint(value) => point = Some(value),
            Attribute::Modulus(value) => modulus = Some(value),
            Attribute::PublicExponent(value) => exponent = Some(value),
            _ => {}
        }
    }
    if let (Some(n), Some(e)) = (modulus, exponent) {
        return Ok(der(0x30, &[der_integer(&n), der_integer(&e)].concat()));
    }
    // CKA_EC_POINT is the 97-byte P-384 point in a DER OCTET STRING: 04 61 04 X Y.
    let point = point.ok_or(EnrollmentError::KeyUnavailable)?;
    match point.as_slice() {
        [0x04, 0x61, rest @ ..] if rest.len() == 97 => Ok(rest.to_vec()),
        _ => Err(EnrollmentError::KeyUnavailable),
    }
}

/// The private key with this id, and whether it is an RSA key.
fn private_key(session: &Session, id: &[u8]) -> Result<(ObjectHandle, bool), EnrollmentError> {
    let key = find(
        session,
        ObjectClass::PRIVATE_KEY,
        Attribute::Id(id.to_vec()),
    )
    .ok_or(EnrollmentError::KeyUnavailable)?;
    let rsa = session
        .get_attributes(key, &[AttributeType::KeyType])
        .ok()
        .and_then(|attributes| attributes.into_iter().next())
        .is_some_and(
            |attribute| matches!(attribute, Attribute::KeyType(kind) if kind == KeyType::RSA),
        );
    Ok((key, rsa))
}

/// An ASN.1 DER ECDSA signature of a digest.
fn ecdsa(session: &Session, key: ObjectHandle, digest: &[u8]) -> Result<Vec<u8>, EnrollmentError> {
    let signature = session
        .sign(&Mechanism::Ecdsa, key, digest)
        .map_err(|_| EnrollmentError::KeyUnavailable)?;
    // PKCS#11 returns r || s.
    let (r, s) = signature.split_at(signature.len() / 2);
    Ok(der(0x30, &[der_integer(r), der_integer(s)].concat()))
}

/// Sign with SHA-384. Return an ASN.1 DER ECDSA signature or an RSA PKCS#1
/// v1.5 signature.
pub fn sign(session: &Session, id: &[u8], message: &[u8]) -> Result<Vec<u8>, EnrollmentError> {
    let (key, rsa) = private_key(session, id)?;
    let digest = ring::digest::digest(&ring::digest::SHA384, message);
    if rsa {
        let info = [&SHA384_INFO[..], digest.as_ref()].concat();
        return session
            .sign(&Mechanism::RsaPkcs, key, &info)
            .map_err(|_| EnrollmentError::KeyUnavailable);
    }
    ecdsa(session, key, digest.as_ref())
}

/// Sign what the Security framework prepared: a digest for an EC key (the
/// result is an ASN.1 DER signature), or a padded block of the key size for
/// an RSA key.
#[cfg(target_os = "macos")]
pub fn sign_prepared(
    session: &Session,
    id: &[u8],
    input: &[u8],
) -> Result<Vec<u8>, EnrollmentError> {
    let (key, rsa) = private_key(session, id)?;
    if rsa {
        return session
            .sign(&Mechanism::RsaX509, key, input)
            .map_err(|_| EnrollmentError::KeyUnavailable);
    }
    ecdsa(session, key, input)
}

/// The `id` attribute of a PKCS#11 URI.
#[cfg(target_os = "linux")]
pub fn uri_id(id: &[u8]) -> String {
    id.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "%{byte:02x}");
        text
    })
}
