//! The issued certificate in the Personal store of the signed-in user.
//! WebView2 and the system browsers find a client certificate there. The
//! issuing CAs go to the intermediate store. No root goes to a trusted store.

use std::ptr;

use enrollment_core::EnrollmentError;
use windows_sys::Win32::Security::Cryptography::{
    CERT_CONTEXT, CERT_FRIENDLY_NAME_PROP_ID, CERT_KEY_PROV_INFO_PROP_ID,
    CERT_STORE_ADD_REPLACE_EXISTING, CRYPT_INTEGER_BLOB, CRYPT_KEY_PROV_INFO,
    CertAddEncodedCertificateToStore, CertCloseStore, CertDeleteCertificateFromStore,
    CertDuplicateCertificateContext, CertEnumCertificatesInStore, CertFreeCertificateContext,
    CertOpenSystemStoreW, CertSetCertificateContextProperty, HCERTSTORE, PKCS_7_ASN_ENCODING,
    X509_ASN_ENCODING,
};
use x509_parser::prelude::FromDer;

use crate::{keys::Storage, wide};

const ENCODING: u32 = X509_ASN_ENCODING | PKCS_7_ASN_ENCODING;

struct Store(HCERTSTORE);

impl Store {
    fn open(name: &str) -> Result<Self, EnrollmentError> {
        let name = wide(name);
        let store = unsafe { CertOpenSystemStoreW(0, name.as_ptr()) };
        if store.is_null() {
            Err(EnrollmentError::StorageUnavailable)
        } else {
            Ok(Self(store))
        }
    }

    fn add(&self, der: &[u8]) -> Result<*const CERT_CONTEXT, EnrollmentError> {
        let mut context = ptr::null_mut();
        let added = unsafe {
            CertAddEncodedCertificateToStore(
                self.0,
                ENCODING,
                der.as_ptr(),
                der.len() as u32,
                CERT_STORE_ADD_REPLACE_EXISTING,
                &mut context,
            )
        };
        if added == 0 {
            Err(EnrollmentError::StorageUnavailable)
        } else {
            Ok(context)
        }
    }

    /// Owned contexts of the certificates with this encoding.
    fn find(&self, wanted: &[u8]) -> Vec<*const CERT_CONTEXT> {
        let mut found = Vec::new();
        let mut context = ptr::null();
        loop {
            context = unsafe { CertEnumCertificatesInStore(self.0, context) };
            if context.is_null() {
                return found;
            }
            let encoded = unsafe {
                std::slice::from_raw_parts(
                    (*context).pbCertEncoded,
                    (*context).cbCertEncoded as usize,
                )
            };
            if encoded == wanted {
                found.push(unsafe { CertDuplicateCertificateContext(context) });
            }
        }
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        unsafe { CertCloseStore(self.0, 0) };
    }
}

fn self_signed(der: &[u8]) -> bool {
    x509_parser::certificate::X509Certificate::from_der(der)
        .is_ok_and(|(_, cert)| cert.subject() == cert.issuer())
}

/// Add the chain and link the leaf to the CNG key `key_name`.
pub fn install(
    chain: &[Vec<u8>],
    key_name: &str,
    storage: Storage,
    friendly_name: &str,
) -> Result<(), EnrollmentError> {
    let leaf = chain.first().ok_or(EnrollmentError::InvalidCertificate)?;
    let intermediates = Store::open("CA")?;
    for certificate in chain.iter().skip(1).filter(|der| !self_signed(der)) {
        let context = intermediates.add(certificate)?;
        unsafe { CertFreeCertificateContext(context) };
    }
    let personal = Store::open("MY")?;
    let context = personal.add(leaf)?;
    let (container, provider) = (wide(key_name), wide(storage.provider()));
    let key_info = CRYPT_KEY_PROV_INFO {
        pwszContainerName: container.as_ptr().cast_mut(),
        pwszProvName: provider.as_ptr().cast_mut(),
        dwProvType: 0,
        dwFlags: 0,
        cProvParam: 0,
        rgProvParam: ptr::null_mut(),
        dwKeySpec: 0,
    };
    let mut name = wide(friendly_name);
    let name_blob = CRYPT_INTEGER_BLOB {
        cbData: (name.len() * 2) as u32,
        pbData: name.as_mut_ptr().cast(),
    };
    let linked = unsafe {
        CertSetCertificateContextProperty(
            context,
            CERT_KEY_PROV_INFO_PROP_ID,
            0,
            ptr::from_ref(&key_info).cast(),
        ) != 0
            && CertSetCertificateContextProperty(
                context,
                CERT_FRIENDLY_NAME_PROP_ID,
                0,
                ptr::from_ref(&name_blob).cast(),
            ) != 0
    };
    unsafe { CertFreeCertificateContext(context) };
    if linked {
        Ok(())
    } else {
        Err(EnrollmentError::StorageUnavailable)
    }
}

/// Delete the leaf. Keep the CAs: another deployment can share them.
pub fn remove(leaf: &[u8]) {
    let Ok(personal) = Store::open("MY") else {
        return;
    };
    for context in personal.find(leaf) {
        // CertDeleteCertificateFromStore frees the context.
        unsafe { CertDeleteCertificateFromStore(context) };
    }
}
