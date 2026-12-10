//! Private keys in the Secure Enclave of the Mac.
//!
//! The app does not save the keys in a keychain: a Secure Enclave key in a
//! keychain needs an app that is signed with a provisioning profile. The
//! Secure Enclave returns each new key as a blob that only this Mac can use.
//! The app keeps the blob in its own state.

use std::{ffi::c_void, ptr};

use enrollment_core::EnrollmentError;
use objc2::{rc::Retained, runtime::AnyObject};
use objc2_foundation::{NSData, NSDictionary, NSNumber, NSString, ns_string};

/// A Security framework object. These objects are also Objective-C objects.
pub type Object = Retained<AnyObject>;
type Attributes = NSDictionary<NSString, AnyObject>;

/// `kSecAccessControlPrivateKeyUsage`.
const PRIVATE_KEY_USAGE: usize = 1 << 30;

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    static kSecAttrKeyType: &'static NSString;
    static kSecAttrKeyTypeECSECPrimeRandom: &'static NSString;
    static kSecAttrKeySizeInBits: &'static NSString;
    static kSecAttrTokenID: &'static NSString;
    static kSecAttrTokenIDSecureEnclave: &'static NSString;
    static kSecAttrKeyClass: &'static NSString;
    static kSecAttrKeyClassPrivate: &'static NSString;
    static kSecPrivateKeyAttrs: &'static NSString;
    static kSecAttrIsPermanent: &'static NSString;
    static kSecAttrAccessControl: &'static NSString;
    static kSecAttrAccessibleWhenUnlockedThisDeviceOnly: &'static AnyObject;
    static kSecKeyAlgorithmECDSASignatureMessageX962SHA384: &'static NSString;
    static kSecKeyAlgorithmECIESEncryptionCofactorVariableIVX963SHA384AESGCM: &'static NSString;

    fn SecAccessControlCreateWithFlags(
        allocator: *const c_void,
        protection: &AnyObject,
        flags: usize,
        error: *mut *mut c_void,
    ) -> *mut AnyObject;
    fn SecKeyCreateRandomKey(parameters: &Attributes, error: *mut *mut c_void) -> *mut AnyObject;
    fn SecKeyCreateWithData(
        data: &NSData,
        attributes: &Attributes,
        error: *mut *mut c_void,
    ) -> *mut AnyObject;
    fn SecKeyCopyAttributes(key: &AnyObject) -> *mut Attributes;
    fn SecKeyCopyPublicKey(key: &AnyObject) -> *mut AnyObject;
    fn SecKeyCopyExternalRepresentation(key: &AnyObject, error: *mut *mut c_void) -> *mut NSData;
    fn SecKeyCreateSignature(
        key: &AnyObject,
        algorithm: &NSString,
        data: &NSData,
        error: *mut *mut c_void,
    ) -> *mut NSData;
    fn SecKeyCreateEncryptedData(
        key: &AnyObject,
        algorithm: &NSString,
        data: &NSData,
        error: *mut *mut c_void,
    ) -> *mut NSData;
    fn SecKeyCreateDecryptedData(
        key: &AnyObject,
        algorithm: &NSString,
        data: &NSData,
        error: *mut *mut c_void,
    ) -> *mut NSData;
    fn SecCertificateCreateWithData(allocator: *const c_void, data: &NSData) -> *mut AnyObject;
    fn SecCertificateCopyKey(certificate: &AnyObject) -> *mut AnyObject;
    fn SecIdentityCreate(
        allocator: *const c_void,
        certificate: &AnyObject,
        key: &AnyObject,
    ) -> *mut AnyObject;
}

/// Take a result that the caller owns. A null result is a failure.
fn owned<T: objc2::Message>(object: *mut T) -> Result<Retained<T>, EnrollmentError> {
    // SAFETY: the Security functions here return null or an object with one
    // reference that belongs to the caller.
    unsafe { Retained::from_raw(object) }.ok_or(EnrollmentError::KeyUnavailable)
}

pub fn attributes(entries: &[(&NSString, &AnyObject)]) -> Retained<Attributes> {
    let (keys, values): (Vec<_>, Vec<_>) = entries.iter().copied().unzip();
    NSDictionary::from_slices(&keys, &values)
}

/// The attributes of a P-384 key in the Secure Enclave, with more entries.
fn enclave_key(more: &[(&NSString, &AnyObject)]) -> Retained<Attributes> {
    let bits = NSNumber::new_isize(384);
    // SAFETY: the statics are constants of the Security framework.
    let mut entries: Vec<(&NSString, &AnyObject)> = unsafe {
        vec![
            (kSecAttrKeyType, kSecAttrKeyTypeECSECPrimeRandom),
            (kSecAttrKeySizeInBits, &bits),
            (kSecAttrTokenID, kSecAttrTokenIDSecureEnclave),
        ]
    };
    entries.extend_from_slice(more);
    attributes(&entries)
}

/// The blob of a Secure Enclave key in the key attributes. The Security
/// framework names this attribute `kSecAttrTokenOID` in a private header.
// shortcut: the attribute name has no public constant; move the keys to the
// data protection keychain when the app is signed with a provisioning profile.
fn blob_attribute() -> &'static NSString {
    ns_string!("toid")
}

/// Make a P-384 key in the Secure Enclave. Return the key and its blob. Without
/// a Secure Enclave the result is `HardwareUnavailable`.
pub fn create() -> Result<(Object, Vec<u8>), EnrollmentError> {
    let unavailable = |_| EnrollmentError::HardwareUnavailable;
    // SAFETY: the arguments are valid objects, and the error pointers can be null.
    let key = unsafe {
        let access = owned(SecAccessControlCreateWithFlags(
            ptr::null(),
            kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            PRIVATE_KEY_USAGE,
            ptr::null_mut(),
        ))
        .map_err(unavailable)?;
        let private = attributes(&[
            (kSecAttrIsPermanent, &NSNumber::new_bool(false)),
            (kSecAttrAccessControl, &access),
        ]);
        let parameters = enclave_key(&[(kSecPrivateKeyAttrs, &private)]);
        owned(SecKeyCreateRandomKey(&parameters, ptr::null_mut())).map_err(unavailable)?
    };
    // SAFETY: the key is a valid SecKey.
    let saved = owned(unsafe { SecKeyCopyAttributes(&key) })?;
    let blob = saved
        .objectForKey(blob_attribute())
        .and_then(|blob| blob.downcast::<NSData>().ok())
        .ok_or(EnrollmentError::HardwareUnavailable)?;
    Ok((key, blob.to_vec()))
}

/// Open a key from its blob. Only the Secure Enclave that made the blob can use it.
pub fn open(blob: &[u8]) -> Result<Object, EnrollmentError> {
    let blob = NSData::with_bytes(blob);
    // SAFETY: the arguments are valid objects. The key data is in the blob attribute.
    unsafe {
        let parameters = enclave_key(&[
            (kSecAttrKeyClass, kSecAttrKeyClassPrivate),
            (blob_attribute(), &blob),
        ]);
        owned(SecKeyCreateWithData(
            &NSData::new(),
            &parameters,
            ptr::null_mut(),
        ))
    }
}

/// The public key as an uncompressed EC point.
pub fn public_key(key: &AnyObject) -> Result<Vec<u8>, EnrollmentError> {
    // SAFETY: the key is a valid SecKey.
    unsafe {
        let public = owned(SecKeyCopyPublicKey(key))?;
        Ok(owned(SecKeyCopyExternalRepresentation(&public, ptr::null_mut()))?.to_vec())
    }
}

/// An ASN.1 DER ECDSA signature of the SHA-384 digest of the message.
pub fn sign(key: &AnyObject, message: &[u8]) -> Result<Vec<u8>, EnrollmentError> {
    // SAFETY: the key is a valid SecKey.
    let signature = unsafe {
        SecKeyCreateSignature(
            key,
            kSecKeyAlgorithmECDSASignatureMessageX962SHA384,
            &NSData::with_bytes(message),
            ptr::null_mut(),
        )
    };
    Ok(owned(signature)?.to_vec())
}

/// Encrypt data for the key. Only the Secure Enclave can decrypt the result.
pub fn seal(key: &AnyObject, data: &[u8]) -> Result<Vec<u8>, EnrollmentError> {
    // SAFETY: the keys are valid SecKeys.
    let sealed = unsafe {
        let public = owned(SecKeyCopyPublicKey(key))?;
        SecKeyCreateEncryptedData(
            &public,
            kSecKeyAlgorithmECIESEncryptionCofactorVariableIVX963SHA384AESGCM,
            &NSData::with_bytes(data),
            ptr::null_mut(),
        )
    };
    Ok(owned(sealed)?.to_vec())
}

pub fn unseal(key: &AnyObject, sealed: &[u8]) -> Result<Vec<u8>, EnrollmentError> {
    // SAFETY: the key is a valid SecKey.
    let data = unsafe {
        SecKeyCreateDecryptedData(
            key,
            kSecKeyAlgorithmECIESEncryptionCofactorVariableIVX963SHA384AESGCM,
            &NSData::with_bytes(sealed),
            ptr::null_mut(),
        )
    };
    Ok(owned(data)?.to_vec())
}

/// The public key of a certificate.
pub fn certificate_key(leaf: &[u8]) -> Result<Object, EnrollmentError> {
    // SAFETY: the arguments are valid objects.
    unsafe {
        let certificate = owned(SecCertificateCreateWithData(
            ptr::null(),
            &NSData::with_bytes(leaf),
        ))?;
        owned(SecCertificateCopyKey(&certificate))
    }
}

/// The certificate and its private key, for a TLS client certificate request.
/// The result is null if the key does not belong to the certificate.
pub fn identity(leaf: &[u8], key: &AnyObject) -> Result<Object, EnrollmentError> {
    // SAFETY: the arguments are valid objects.
    unsafe {
        let certificate = owned(SecCertificateCreateWithData(
            ptr::null(),
            &NSData::with_bytes(leaf),
        ))?;
        owned(SecIdentityCreate(ptr::null(), &certificate, key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// These tests need the Secure Enclave of the Mac that runs them.
    #[test]
    fn a_key_signs_and_opens_again_from_its_blob() {
        let (key, blob) = create().expect("create");
        let public = public_key(&key).expect("public key");
        assert_eq!((public.len(), public[0]), (97, 0x04));
        let again = open(&blob).expect("open");
        assert_eq!(public_key(&again).expect("public key"), public);
        let signature = sign(&again, b"message").expect("sign");
        ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P384_SHA384_ASN1, &public)
            .verify(b"message", &signature)
            .expect("verify");
    }

    #[test]
    fn sealed_data_opens_with_the_same_key_only() {
        let (key, blob) = create().expect("create");
        let sealed = seal(&key, b"state").expect("seal");
        assert_ne!(sealed, b"state");
        assert_eq!(
            unseal(&open(&blob).expect("open"), &sealed).expect("unseal"),
            b"state"
        );
        let (other, _) = create().expect("create");
        assert!(unseal(&other, &sealed).is_err());
    }
}
