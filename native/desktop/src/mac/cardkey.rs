//! A `SecKey` for a private key that is not in this Mac, such as a key on a
//! security key. WKWebView signs the TLS handshake with it in the app process.
//!
//! The smart card driver of macOS cannot sign with the retired PIV slots: it
//! offers them for key management only. So the app makes its own key with
//! `SecKeyCreate` and a `SecKeyDescriptor`. Both are in a private header of the
//! Security framework (`SecKeyPriv.h`, descriptor version 4).
//!
//! The key answers two requests only: an ECDSA signature of a digest, and the
//! raw RSA operation on a padded block. The Security framework reduces all
//! other signature algorithms to these, so it does the hashing and the padding.
// shortcut: the descriptor is private API, replace it with a CryptoTokenKit
// extension when the app is signed with a provisioning profile.

use std::{
    ffi::{c_char, c_void},
    ptr,
    sync::{Arc, Mutex},
};

use enrollment_core::EnrollmentError;
use objc2::{rc::Retained, runtime::AnyObject};
use objc2_foundation::{NSData, NSDictionary, NSNumber, NSString};

use super::enclave::{self, Object};

/// Sign a digest (EC key, the result is an ASN.1 DER signature) or a padded
/// block of the key size (RSA key).
pub type Sign = Box<dyn Fn(&[u8]) -> Result<Vec<u8>, EnrollmentError> + Send + Sync>;

struct Context {
    sign: Sign,
    public: Object,
    attributes: Retained<NSDictionary<NSString, AnyObject>>,
    /// The size of the modulus or of one coordinate, in bytes.
    block: usize,
    ec: bool,
}

// SAFETY: a SecKey and an immutable dictionary are thread safe.
unsafe impl Send for Context {}
unsafe impl Sync for Context {}

/// The context of each live key, by the address of the key. Thus the code does
/// not need the layout of the private `struct __SecKey`.
static KEYS: Mutex<Vec<(usize, Arc<Context>)>> = Mutex::new(Vec::new());

fn context(key: *const c_void) -> Option<Arc<Context>> {
    let keys = KEYS.lock().ok()?;
    keys.iter()
        .find(|(address, _)| *address == key as usize)
        .map(|(_, context)| context.clone())
}

type Operation = unsafe extern "C" fn(
    *mut c_void,
    isize,
    &NSString,
    *const c_void,
    isize,
    *const NSData,
    *const c_void,
    *mut *mut c_void,
) -> *mut c_void;

/// `SecKeyDescriptor`, version 4. The app sets no callback in the unnamed fields.
#[repr(C)]
struct Descriptor {
    version: u32,
    name: *const c_char,
    extra_bytes: u32,
    init: unsafe extern "C" fn(*mut c_void, *const u8, isize, u32) -> i32,
    destroy: unsafe extern "C" fn(*mut c_void),
    /// rawSign, rawVerify, encrypt, decrypt, compute.
    _legacy: [*const c_void; 5],
    block_size: unsafe extern "C" fn(*mut c_void) -> usize,
    copy_dictionary: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    /// describe, getAlgorithmID, copyPublic, copyWrapKey, copyUnwrapKey,
    /// copyExternalRepresentation.
    _unused: [*const c_void; 6],
    copy_public_key: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    copy_operation_result: Operation,
    is_equal: unsafe extern "C" fn(*mut c_void, *mut c_void) -> bool,
    /// createDuplicate, setParameter.
    _rest: [*const c_void; 2],
}

// SAFETY: the descriptor is constant.
unsafe impl Sync for Descriptor {}

static DESCRIPTOR: Descriptor = Descriptor {
    version: 4,
    name: c"OpenDefenceCardKey".as_ptr(),
    extra_bytes: 0,
    init,
    destroy,
    _legacy: [ptr::null(); 5],
    block_size,
    copy_dictionary,
    _unused: [ptr::null(); 6],
    copy_public_key,
    copy_operation_result: operation,
    is_equal,
    _rest: [ptr::null(); 2],
};

/// `kSecKeyOperationTypeSign`.
const SIGN: isize = 0;
/// `kSecKeyOperationModeCheckIfSupported`.
const CHECK: isize = 1;
/// `errSecAuthFailed`.
const AUTH_FAILED: isize = -25293;

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    static kSecAttrKeyType: &'static NSString;
    static kSecAttrKeyTypeECSECPrimeRandom: &'static NSString;
    static kSecAttrKeySizeInBits: &'static NSString;
    static kSecAttrKeyClass: &'static NSString;
    static kSecAttrKeyClassPrivate: &'static NSString;
    static kSecKeyAlgorithmECDSASignatureDigestX962: &'static NSString;
    static kSecKeyAlgorithmRSASignatureRaw: &'static NSString;

    fn SecKeyCreate(
        allocator: *const c_void,
        descriptor: *const Descriptor,
        data: *const u8,
        length: isize,
        encoding: u32,
    ) -> *mut AnyObject;
    fn SecKeyCopyAttributes(key: &AnyObject) -> *mut NSDictionary<NSString, AnyObject>;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFNull: &'static AnyObject;
    static kCFBooleanTrue: &'static AnyObject;
    static kCFErrorDomainOSStatus: &'static NSString;
    fn CFErrorCreate(
        allocator: *const c_void,
        domain: &NSString,
        code: isize,
        user_info: *const c_void,
    ) -> *mut c_void;
}

/// A reference that the caller of a callback owns.
fn give<T: objc2::Message>(object: &T) -> *mut c_void {
    Retained::into_raw(object.retain()).cast()
}

unsafe extern "C" fn init(key: *mut c_void, data: *const u8, _: isize, _: u32) -> i32 {
    // SAFETY: `new` gives the raw pointer of an `Arc<Context>` as the key data.
    let context = unsafe { Arc::from_raw(data.cast::<Context>()) };
    match KEYS.lock() {
        Ok(mut keys) => {
            keys.push((key as usize, context));
            0
        }
        Err(_) => -1,
    }
}

unsafe extern "C" fn destroy(key: *mut c_void) {
    if let Ok(mut keys) = KEYS.lock() {
        keys.retain(|(address, _)| *address != key as usize);
    }
}

unsafe extern "C" fn block_size(key: *mut c_void) -> usize {
    context(key).map_or(0, |context| context.block)
}

unsafe extern "C" fn copy_dictionary(key: *mut c_void) -> *mut c_void {
    context(key).map_or(ptr::null_mut(), |context| give(&*context.attributes))
}

unsafe extern "C" fn copy_public_key(key: *mut c_void) -> *mut c_void {
    context(key).map_or(ptr::null_mut(), |context| give(&*context.public))
}

/// Two keys of the same type and size have the same attributes, so compare the keys.
unsafe extern "C" fn is_equal(a: *mut c_void, b: *mut c_void) -> bool {
    matches!((context(a), context(b)), (Some(a), Some(b)) if Arc::ptr_eq(&a, &b))
}

/// `copyOperationResult`: a null object means "not this algorithm", and the
/// framework then asks for a simpler one.
unsafe extern "C" fn operation(
    key: *mut c_void,
    operation: isize,
    algorithm: &NSString,
    _all: *const c_void,
    mode: isize,
    input: *const NSData,
    _input2: *const c_void,
    error: *mut *mut c_void,
) -> *mut c_void {
    let Some(context) = context(key) else {
        return ptr::null_mut();
    };
    // SAFETY: the statics are constants of the frameworks.
    let (wanted, null, yes) = unsafe {
        let wanted = if context.ec {
            kSecKeyAlgorithmECDSASignatureDigestX962
        } else {
            kSecKeyAlgorithmRSASignatureRaw
        };
        (wanted, kCFNull, kCFBooleanTrue)
    };
    if operation != SIGN || algorithm != wanted {
        return give(null);
    }
    if mode == CHECK {
        return give(yes);
    }
    // SAFETY: a signature request has a CFData input or none.
    let signature = unsafe { input.as_ref() }
        .ok_or(EnrollmentError::KeyUnavailable)
        .and_then(|input| (context.sign)(&input.to_vec()));
    match signature {
        Ok(signature) => give(&*NSData::with_bytes(&signature)),
        Err(_) => {
            if !error.is_null() {
                // SAFETY: the pointer is valid for one write, and the caller
                // releases the error.
                unsafe {
                    *error = CFErrorCreate(
                        ptr::null(),
                        kCFErrorDomainOSStatus,
                        AUTH_FAILED,
                        ptr::null(),
                    );
                }
            }
            ptr::null_mut()
        }
    }
}

/// The private key of a public key. `sign` makes the signatures.
pub fn new(public: Object, sign: Sign) -> Result<Object, EnrollmentError> {
    // SAFETY: the key is a valid SecKey, and the statics are constants.
    let (attributes, bits, ec) = unsafe {
        let of_public = Retained::from_raw(SecKeyCopyAttributes(&public))
            .ok_or(EnrollmentError::KeyUnavailable)?;
        let (Some(kind), Some(size)) = (
            of_public.objectForKey(kSecAttrKeyType),
            of_public.objectForKey(kSecAttrKeySizeInBits),
        ) else {
            return Err(EnrollmentError::KeyUnavailable);
        };
        let bits = size
            .downcast_ref::<NSNumber>()
            .map_or(0, |size| size.as_usize());
        let ec = kind
            .downcast_ref::<NSString>()
            .is_some_and(|kind| kind == kSecAttrKeyTypeECSECPrimeRandom);
        let attributes = enclave::attributes(&[
            (kSecAttrKeyType, &kind),
            (kSecAttrKeySizeInBits, &size),
            (kSecAttrKeyClass, kSecAttrKeyClassPrivate),
        ]);
        (attributes, bits, ec)
    };
    // The app offers P-384, RSA-4096 and RSA-2048 keys only.
    let offered: &[usize] = if ec { &[384] } else { &[4096, 2048] };
    if !offered.contains(&bits) {
        return Err(EnrollmentError::KeyUnavailable);
    }
    let context = Arc::into_raw(Arc::new(Context {
        sign,
        public,
        attributes,
        block: bits / 8,
        ec,
    }));
    // SAFETY: the descriptor is static, and `init` takes the context.
    let key = unsafe { SecKeyCreate(ptr::null(), &DESCRIPTOR, context.cast(), 0, 0) };
    // SAFETY: the result is null or a key with one reference for the caller.
    unsafe { Retained::from_raw(key) }.ok_or(EnrollmentError::KeyUnavailable)
}

#[cfg(test)]
mod tests {
    use ring::signature::{
        ECDSA_P384_SHA384_ASN1, RSA_PKCS1_2048_8192_SHA384, RSA_PSS_2048_8192_SHA256,
        RSA_PSS_2048_8192_SHA384, UnparsedPublicKey, VerificationAlgorithm,
    };

    use super::*;

    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        static kSecAttrKeyTypeRSA: &'static NSString;
        static kSecKeyAlgorithmECDSASignatureMessageX962SHA384: &'static NSString;
        static kSecKeyAlgorithmRSASignatureMessagePKCS1v15SHA384: &'static NSString;
        static kSecKeyAlgorithmRSASignatureMessagePSSSHA256: &'static NSString;
        static kSecKeyAlgorithmRSASignatureMessagePSSSHA384: &'static NSString;
        fn SecKeyCreateRandomKey(
            parameters: &NSDictionary<NSString, AnyObject>,
            error: *mut *mut c_void,
        ) -> *mut AnyObject;
        fn SecKeyCopyPublicKey(key: &AnyObject) -> *mut AnyObject;
        fn SecKeyCreateSignature(
            key: &AnyObject,
            algorithm: &NSString,
            data: &NSData,
            error: *mut *mut c_void,
        ) -> *mut NSData;
    }

    struct Software(Object);
    // SAFETY: a SecKey is thread safe.
    unsafe impl Send for Software {}
    unsafe impl Sync for Software {}

    fn sign(key: &AnyObject, algorithm: &NSString, data: &[u8]) -> Option<Vec<u8>> {
        // SAFETY: the arguments are valid objects.
        let signature = unsafe {
            Retained::from_raw(SecKeyCreateSignature(
                key,
                algorithm,
                &NSData::with_bytes(data),
                ptr::null_mut(),
            ))
        };
        signature.map(|signature| signature.to_vec())
    }

    fn software(kind: &'static NSString, bits: isize) -> Object {
        // SAFETY: the arguments are valid objects, and the statics are constants.
        unsafe {
            let parameters = enclave::attributes(&[
                (kSecAttrKeyType, kind),
                (kSecAttrKeySizeInBits, &NSNumber::new_isize(bits)),
            ]);
            Retained::from_raw(SecKeyCreateRandomKey(&parameters, ptr::null_mut()))
                .expect("software key")
        }
    }

    fn public(key: &AnyObject) -> Object {
        // SAFETY: the key is a valid SecKey.
        unsafe { Retained::from_raw(SecKeyCopyPublicKey(key)) }.expect("public key")
    }

    /// A key that a software key backs. The software key gets only the two
    /// requests that a card can answer. Return the key and its public key.
    fn key(kind: &'static NSString, bits: isize) -> (Object, Vec<u8>) {
        let software = Software(software(kind, bits));
        let bytes = enclave::public_key(&software.0).expect("public key bytes");
        // SAFETY: the static is a constant of the Security framework.
        let ec = kind == unsafe { kSecAttrKeyTypeECSECPrimeRandom };
        let card = new(
            public(&software.0),
            Box::new(move |input| {
                let software = &software;
                // SAFETY: the statics are constants of the Security framework.
                let primitive = unsafe {
                    if ec {
                        kSecKeyAlgorithmECDSASignatureDigestX962
                    } else {
                        kSecKeyAlgorithmRSASignatureRaw
                    }
                };
                sign(&software.0, primitive, input).ok_or(EnrollmentError::KeyUnavailable)
            }),
        )
        .expect("card key");
        (card, bytes)
    }

    fn check(
        key: &(Object, Vec<u8>),
        algorithm: &NSString,
        verify: &'static dyn VerificationAlgorithm,
    ) {
        let signature = sign(&key.0, algorithm, b"message").expect("signature");
        UnparsedPublicKey::new(verify, &key.1)
            .verify(b"message", &signature)
            .expect("verify");
    }

    /// These tests fail when a new macOS changes the private key descriptor.
    #[test]
    fn a_p384_key_signs_through_the_digest_request() {
        // SAFETY: the statics are constants of the Security framework.
        unsafe {
            check(
                &key(kSecAttrKeyTypeECSECPrimeRandom, 384),
                kSecKeyAlgorithmECDSASignatureMessageX962SHA384,
                &ECDSA_P384_SHA384_ASN1,
            );
        }
    }

    #[test]
    fn rsa_keys_sign_through_the_raw_request() {
        for bits in [4096, 2048] {
            // SAFETY: the statics are constants of the Security framework.
            unsafe {
                let key = key(kSecAttrKeyTypeRSA, bits);
                check(
                    &key,
                    kSecKeyAlgorithmRSASignatureMessagePKCS1v15SHA384,
                    &RSA_PKCS1_2048_8192_SHA384,
                );
                // TLS 1.3 asks for PSS.
                check(
                    &key,
                    kSecKeyAlgorithmRSASignatureMessagePSSSHA256,
                    &RSA_PSS_2048_8192_SHA256,
                );
                check(
                    &key,
                    kSecKeyAlgorithmRSASignatureMessagePSSSHA384,
                    &RSA_PSS_2048_8192_SHA384,
                );
            }
        }
    }

    #[test]
    fn a_p256_key_is_refused() {
        // SAFETY: the static is a constant of the Security framework.
        let key = software(unsafe { kSecAttrKeyTypeECSECPrimeRandom }, 256);
        assert!(
            new(
                public(&key),
                Box::new(|_| Err(EnrollmentError::KeyUnavailable))
            )
            .is_err()
        );
    }
}
