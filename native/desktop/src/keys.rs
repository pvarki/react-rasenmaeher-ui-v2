//! The device key of one deployment: on a security key with PIV, in the TPM
//! through the Microsoft Platform Crypto Provider, or in the Microsoft Software
//! Key Storage Provider with export disabled.
//!
//! The app makes a security key and signs with it through ykcs11, as on Linux.
//! WebView2 signs the TLS handshake through the Microsoft Smart Card Key
//! Storage Provider. That provider reaches the key through the YubiKey
//! minidriver and asks for the PIN itself.
//!
//! A TPM key counts as a TEE key: firmware TPMs, such as AMD fTPM and Intel
//! PTT, run in the processor's trusted execution environment. Some TPMs create
//! a key that they cannot use: an AMD fTPM creates a P-384 key but rejects a
//! SHA-384 digest. Each new TPM key signs a test message before the core gets it.

use std::{
    ffi::c_void,
    path::{Path, PathBuf},
    ptr,
    sync::{Mutex, OnceLock},
};

use enrollment_core::{
    DeviceKey, EnrollmentError, KeyAlgorithm, KeyProtection, KeyProvider, KeySecurity,
};
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_PAD_PKCS1, BCRYPT_PKCS1_PADDING_INFO, NCRYPT_KEY_HANDLE, NCRYPT_PROV_HANDLE,
    NCRYPT_SILENT_FLAG, NCryptCreatePersistedKey, NCryptDeleteKey, NCryptEnumKeys, NCryptExportKey,
    NCryptFinalizeKey, NCryptFreeBuffer, NCryptFreeObject, NCryptGetProperty, NCryptKeyName,
    NCryptOpenKey, NCryptOpenStorageProvider, NCryptSetProperty, NCryptSignHash,
};

use crate::{
    der::{der, der_integer},
    piv, wide,
};

const PIV: &str = "piv:";
/// The provider that reaches the keys of a smart card through its minidriver.
const SMART_CARD: &str = "Microsoft Smart Card Key Storage Provider";
/// The state folder, for the files that name the security key slot of a key.
static DIRECTORY: OnceLock<PathBuf> = OnceLock::new();

/// Keep the slot files in the state folder. Call this before the first key.
pub fn configure(directory: &Path) {
    let _ = DIRECTORY.set(directory.to_owned());
}

/// The key reference of a security key slot.
pub fn piv_reference(slot: &piv::Slot) -> String {
    format!("{PIV}{}", slot.text())
}

/// The security key slot of a saved key reference.
pub fn piv_slot(reference: &str) -> Option<piv::Slot> {
    piv::Slot::parse(reference.strip_prefix(PIV)?)
}

/// Where a key is. The key reference names it.
#[derive(Clone, Copy, PartialEq)]
pub enum Storage {
    Tpm,
    Software,
}

impl Storage {
    pub fn provider(self) -> &'static str {
        match self {
            Self::Tpm => "Microsoft Platform Crypto Provider",
            Self::Software => "Microsoft Software Key Storage Provider",
        }
    }

    fn reference(self) -> &'static str {
        match self {
            Self::Tpm => "tpm",
            Self::Software => "software",
        }
    }

    /// The storage that a saved key reference names.
    pub fn from_reference(reference: &str) -> Option<Self> {
        [Self::Tpm, Self::Software]
            .into_iter()
            .find(|storage| storage.reference() == reference)
    }
}

fn ok(status: i32) -> Result<(), EnrollmentError> {
    if status == 0 {
        Ok(())
    } else {
        Err(EnrollmentError::KeyUnavailable)
    }
}

/// A CNG handle that `NCryptFreeObject` releases.
struct Handle(usize);

impl Drop for Handle {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { NCryptFreeObject(self.0) };
        }
    }
}

fn open_provider(storage: Storage) -> Result<Handle, EnrollmentError> {
    open_provider_named(storage.provider())
}

fn open_provider_named(provider: &str) -> Result<Handle, EnrollmentError> {
    let mut handle: NCRYPT_PROV_HANDLE = 0;
    let name = wide(provider);
    ok(unsafe { NCryptOpenStorageProvider(&mut handle, name.as_ptr(), 0) })?;
    Ok(Handle(handle))
}

fn set_u32(key: &Handle, property: &str, value: u32) -> Result<(), EnrollmentError> {
    let property = wide(property);
    let bytes = value.to_le_bytes();
    ok(unsafe { NCryptSetProperty(key.0, property.as_ptr(), bytes.as_ptr(), 4, 0) })
}

/// Call a CNG function that fills a buffer: once for the size, once for the data.
fn read_buffer(
    mut call: impl FnMut(*mut u8, u32, *mut u32) -> i32,
) -> Result<Vec<u8>, EnrollmentError> {
    let mut size = 0;
    ok(call(ptr::null_mut(), 0, &mut size))?;
    let mut buffer = vec![0; size as usize];
    ok(call(buffer.as_mut_ptr(), size, &mut size))?;
    buffer.truncate(size as usize);
    Ok(buffer)
}

fn export(key: &Handle, blob: &str) -> Result<Vec<u8>, EnrollmentError> {
    let blob = wide(blob);
    read_buffer(|output, size, written| unsafe {
        NCryptExportKey(
            key.0,
            0,
            blob.as_ptr(),
            ptr::null(),
            output,
            size,
            written,
            0,
        )
    })
}

fn property(key: &Handle, name: &str) -> Result<Vec<u8>, EnrollmentError> {
    let name = wide(name);
    read_buffer(|output, size, written| unsafe {
        NCryptGetProperty(key.0, name.as_ptr(), output, size, written, 0)
    })
}

/// A PKCS#1 RSAPublicKey or an uncompressed EC point from a CNG public key blob.
fn public_key(key: &Handle, algorithm: KeyAlgorithm) -> Result<Vec<u8>, EnrollmentError> {
    let field = |blob: &[u8], index: usize| -> usize {
        blob.get(index * 4..index * 4 + 4)
            .and_then(|b| b.try_into().ok())
            .map_or(0, u32::from_le_bytes) as usize
    };
    match algorithm {
        // BCRYPT_RSAKEY_BLOB: magic, bits, exponent size, modulus size, 0, 0.
        KeyAlgorithm::Rsa4096 | KeyAlgorithm::Rsa2048 => {
            let blob = export(key, "RSAPUBLICBLOB")?;
            let (exponent, modulus) = (field(&blob, 2), field(&blob, 3));
            let e = blob.get(24..24 + exponent);
            let n = blob.get(24 + exponent..24 + exponent + modulus);
            let (Some(e), Some(n)) = (e, n) else {
                return Err(EnrollmentError::KeyUnavailable);
            };
            Ok(der(0x30, &[der_integer(n), der_integer(e)].concat()))
        }
        // BCRYPT_ECCKEY_BLOB: magic, coordinate size, X, Y.
        KeyAlgorithm::EcdsaP384 => {
            let blob = export(key, "ECCPUBLICBLOB")?;
            let size = field(&blob, 1);
            let point = blob
                .get(8..8 + 2 * size)
                .ok_or(EnrollmentError::KeyUnavailable)?;
            Ok([&[0x04], point].concat())
        }
    }
}

/// The algorithm group of a key, such as "RSA" or "ECDSA".
fn algorithm_group(key: &Handle) -> Result<String, EnrollmentError> {
    let group: Vec<u16> = property(key, "Algorithm Group")?
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .take_while(|unit| *unit != 0)
        .collect();
    Ok(String::from_utf16_lossy(&group))
}

/// A PKCS#1 RSAPublicKey or an uncompressed EC point of a key of any type.
fn any_public_key(key: &Handle) -> Result<Vec<u8>, EnrollmentError> {
    // public_key reads the key size from the blob, so one RSA size serves all.
    if algorithm_group(key)?.starts_with("RSA") {
        public_key(key, KeyAlgorithm::Rsa2048)
    } else {
        public_key(key, KeyAlgorithm::EcdsaP384)
    }
}

fn sign(key: &Handle, message: &[u8]) -> Result<Vec<u8>, EnrollmentError> {
    let digest = ring::digest::digest(&ring::digest::SHA384, message);
    let rsa = algorithm_group(key)?.starts_with("RSA");
    let hash_name = wide("SHA384");
    let padding = BCRYPT_PKCS1_PADDING_INFO {
        pszAlgId: hash_name.as_ptr(),
    };
    let (padding, flags): (*const c_void, u32) = if rsa {
        (ptr::from_ref(&padding).cast(), BCRYPT_PAD_PKCS1)
    } else {
        (ptr::null(), 0)
    };
    let digest = digest.as_ref();
    let signature = read_buffer(|output, size, written| unsafe {
        NCryptSignHash(
            key.0,
            padding,
            digest.as_ptr(),
            digest.len() as u32,
            output,
            size,
            written,
            flags,
        )
    })?;
    if rsa {
        return Ok(signature);
    }
    // CNG returns r || s. The core expects an ASN.1 DER ECDSA signature.
    let (r, s) = signature.split_at(signature.len() / 2);
    Ok(der(0x30, &[der_integer(r), der_integer(s)].concat()))
}

/// A NUL-terminated UTF-16 string.
unsafe fn wide_text(text: *const u16) -> String {
    if text.is_null() {
        return String::new();
    }
    let length = (0..)
        .take_while(|&index| unsafe { *text.add(index) } != 0)
        .count();
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, length) })
}

/// The smart card container of the key with this public key. Listing the keys
/// and reading a public key need no PIN.
fn smart_card_container(wanted: &[u8]) -> Result<String, EnrollmentError> {
    let provider = open_provider_named(SMART_CARD)?;
    let mut state: *mut c_void = ptr::null_mut();
    let mut found = None;
    while found.is_none() {
        let mut name: *mut NCryptKeyName = ptr::null_mut();
        let status = unsafe {
            NCryptEnumKeys(
                provider.0,
                ptr::null(),
                &mut name,
                &mut state,
                NCRYPT_SILENT_FLAG,
            )
        };
        if status != 0 || name.is_null() {
            break;
        }
        let container = unsafe { wide_text((*name).pszName) };
        unsafe { NCryptFreeBuffer(name.cast()) };
        let mut key: NCRYPT_KEY_HANDLE = 0;
        let wide_name = wide(&container);
        let opened = unsafe {
            NCryptOpenKey(
                provider.0,
                &mut key,
                wide_name.as_ptr(),
                0,
                NCRYPT_SILENT_FLAG,
            )
        };
        let key = Handle(key);
        if opened == 0 && any_public_key(&key).is_ok_and(|public| public == wanted) {
            found = Some(container);
        }
    }
    if !state.is_null() {
        unsafe { NCryptFreeBuffer(state) };
    }
    // Without the YubiKey minidriver, Windows sees no key in a retired slot.
    found.ok_or(EnrollmentError::HardwareUnavailable)
}

/// The CNG container and provider of a saved key, for the certificate store.
pub fn container(name: &str, reference: &str) -> Result<(String, &'static str), EnrollmentError> {
    if let Some(slot) = piv_slot(reference) {
        let public_key = piv::with(|card| card.public_key(&slot))?;
        return Ok((smart_card_container(&public_key)?, SMART_CARD));
    }
    let storage = Storage::from_reference(reference).ok_or(EnrollmentError::KeyUnavailable)?;
    Ok((name.to_owned(), storage.provider()))
}

/// The key of one deployment. The name comes from an id in the saved list.
pub struct CngKeys {
    pub name: String,
    /// Where this enrollment keeps the key: on the security key, or else on this
    /// computer. Decided at the first key request after a key removal.
    on_card: Mutex<Option<bool>>,
}

impl CngKeys {
    /// Whether this enrollment keeps the key on the security key: when one is
    /// plugged in at the first key request, as on Linux.
    // shortcut: a plugged-in security key always wins, make it a choice of the user or the deployment before a release.
    fn on_card(&self) -> bool {
        let Ok(mut choice) = self.on_card.lock() else {
            return false;
        };
        *choice.get_or_insert_with(|| piv::with(|_| Ok(())).is_ok())
    }

    /// The file that names the security key slot of this key. A PIV key has no
    /// label, so the app keeps the slot to remove the key later.
    fn slot_file(&self) -> Result<PathBuf, EnrollmentError> {
        DIRECTORY
            .get()
            .map(|directory| directory.join(format!("{}.piv", self.name)))
            .ok_or(EnrollmentError::StorageUnavailable)
    }

    fn create_on_card(&self, algorithm: KeyAlgorithm) -> Result<DeviceKey, EnrollmentError> {
        self.remove()?;
        piv::with(|card| {
            let slot = card.generate(algorithm)?;
            let created = std::fs::write(self.slot_file()?, slot.text())
                .map_err(|_| EnrollmentError::StorageUnavailable)
                .and_then(|()| card.public_key(&slot));
            match created {
                Ok(public_key) => Ok(DeviceKey {
                    reference: piv_reference(&slot),
                    algorithm,
                    public_key,
                    security: KeySecurity::SecurityKey,
                }),
                Err(error) => {
                    let _ = card.remove(&slot);
                    Err(error)
                }
            }
        })
    }

    fn open(&self, storage: Storage) -> Result<Handle, EnrollmentError> {
        let provider = open_provider(storage)?;
        let mut key: NCRYPT_KEY_HANDLE = 0;
        let name = wide(&self.name);
        ok(unsafe { NCryptOpenKey(provider.0, &mut key, name.as_ptr(), 0, NCRYPT_SILENT_FLAG) })?;
        Ok(Handle(key))
    }

    fn create_in(
        &self,
        storage: Storage,
        algorithm: KeyAlgorithm,
    ) -> Result<Handle, EnrollmentError> {
        let provider = open_provider(storage)?;
        let (algorithm_id, length) = match algorithm {
            KeyAlgorithm::Rsa4096 => ("RSA", Some(4096)),
            KeyAlgorithm::Rsa2048 => ("RSA", Some(2048)),
            KeyAlgorithm::EcdsaP384 => ("ECDSA_P384", None),
        };
        let mut handle: NCRYPT_KEY_HANDLE = 0;
        let (algorithm_id, name) = (wide(algorithm_id), wide(&self.name));
        ok(unsafe {
            NCryptCreatePersistedKey(
                provider.0,
                &mut handle,
                algorithm_id.as_ptr(),
                name.as_ptr(),
                0,
                0,
            )
        })?;
        let key = Handle(handle);
        if let Some(bits) = length {
            set_u32(&key, "Length", bits)?;
        }
        // Export policy 0: the provider refuses to export the private key. A TPM
        // never exports a private key.
        if storage == Storage::Software {
            set_u32(&key, "Export Policy", 0)?;
        }
        ok(unsafe { NCryptFinalizeKey(key.0, NCRYPT_SILENT_FLAG) })?;
        Ok(key)
    }
}

/// The keys of one deployment.
pub fn provider(name: String) -> Box<dyn KeyProvider> {
    Box::new(CngKeys {
        name,
        on_card: Mutex::new(None),
    })
}

impl KeyProvider for CngKeys {
    fn create(
        &self,
        algorithm: KeyAlgorithm,
        protection: KeyProtection,
    ) -> Result<DeviceKey, EnrollmentError> {
        let (storage, security) = match protection {
            KeyProtection::SecureElement if self.on_card() => {
                return self.create_on_card(algorithm);
            }
            // The user chose the security key: nothing weaker counts.
            _ if self.on_card() => return Err(EnrollmentError::HardwareUnavailable),
            KeyProtection::Tee => (Storage::Tpm, KeySecurity::Tee),
            // The core asks for RSA-2048 only with hardware protection.
            KeyProtection::Software if algorithm != KeyAlgorithm::Rsa2048 => {
                (Storage::Software, KeySecurity::Software)
            }
            _ => return Err(EnrollmentError::HardwareUnavailable),
        };
        self.remove()?;
        let created = self.create_in(storage, algorithm).and_then(|key| {
            // The core signs its CSR with SHA-384. A TPM that cannot do that is no use.
            sign(&key, b"test")?;
            Ok(key)
        });
        let key = match (created, storage) {
            (Ok(key), _) => key,
            (Err(_), Storage::Tpm) => {
                self.remove()?;
                return Err(EnrollmentError::HardwareUnavailable);
            }
            (Err(error), Storage::Software) => return Err(error),
        };
        Ok(DeviceKey {
            reference: storage.reference().into(),
            algorithm,
            public_key: public_key(&key, algorithm)?,
            security,
        })
    }

    fn sign_csr(&self, reference: String, message: Vec<u8>) -> Result<Vec<u8>, EnrollmentError> {
        if let Some(slot) = piv_slot(&reference) {
            return piv::with(|card| card.sign(&slot, &message));
        }
        let storage = Storage::from_reference(&reference).ok_or(EnrollmentError::KeyUnavailable)?;
        sign(&self.open(storage)?, &message)
    }

    fn remove(&self) -> Result<(), EnrollmentError> {
        // The user can plug in or remove the security key before the next key request.
        if let Ok(mut choice) = self.on_card.lock() {
            *choice = None;
        }
        let file = self.slot_file()?;
        if let Some(slot) = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| piv::Slot::parse(&text))
        {
            // shortcut: an unplugged security key keeps its key, ask the user to plug it in before a release.
            let _ = piv::with(|card| card.remove_unconfirmed(&slot));
            std::fs::remove_file(&file).map_err(|_| EnrollmentError::StorageUnavailable)?;
        }
        for storage in [Storage::Tpm, Storage::Software] {
            if let Ok(key) = self.open(storage) {
                ok(unsafe { NCryptDeleteKey(key.0, 0) })?;
                // NCryptDeleteKey frees the handle.
                std::mem::forget(key);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This test needs a security key with a certificate in a retired slot,
    /// ykcs11 and the YubiKey minidriver. It asks for no PIN.
    #[test]
    #[ignore]
    fn the_minidriver_finds_each_enrolled_slot() {
        let (serial, used) =
            piv::with(|card| Ok((card.serial().to_owned(), card.used()))).expect("card");
        // ykcs11 shows a slot with a key but no certificate with its attestation.
        // The minidriver shows only the slots with a certificate.
        let enrolled: Vec<u8> = used
            .into_iter()
            .filter_map(|(id, certificate)| {
                use x509_parser::prelude::FromDer;
                let der = certificate?;
                let (_, parsed) = x509_parser::certificate::X509Certificate::from_der(&der).ok()?;
                let attestation = parsed
                    .issuer()
                    .iter_common_name()
                    .any(|name| name.as_str() == Ok("Yubico PIV Attestation"));
                (!attestation).then_some(id)
            })
            .collect();
        assert!(!enrolled.is_empty(), "no slot with a certificate");
        for id in enrolled {
            let slot = piv::Slot {
                serial: serial.clone(),
                id,
            };
            let (container, provider) =
                container("unused", &piv_reference(&slot)).expect("container");
            assert_eq!(provider, SMART_CARD);
            println!("slot {}: {container}", piv::slot_name(id));
        }
    }
}
