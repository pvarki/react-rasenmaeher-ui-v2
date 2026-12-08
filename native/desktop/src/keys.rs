//! The device key of one deployment: in the TPM through the Microsoft Platform
//! Crypto Provider, or in the Microsoft Software Key Storage Provider with
//! export disabled.
//!
//! A TPM key counts as a TEE key: firmware TPMs, such as AMD fTPM and Intel
//! PTT, run in the processor's trusted execution environment. Some TPMs create
//! a key that they cannot use: an AMD fTPM creates a P-384 key but rejects a
//! SHA-384 digest. Each new TPM key signs a test message before the core gets it.

use std::{ffi::c_void, ptr};

use enrollment_core::{
    DeviceKey, EnrollmentError, KeyAlgorithm, KeyProtection, KeyProvider, KeySecurity,
};
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_PAD_PKCS1, BCRYPT_PKCS1_PADDING_INFO, NCRYPT_KEY_HANDLE, NCRYPT_PROV_HANDLE,
    NCRYPT_SILENT_FLAG, NCryptCreatePersistedKey, NCryptDeleteKey, NCryptExportKey,
    NCryptFinalizeKey, NCryptFreeObject, NCryptGetProperty, NCryptOpenKey,
    NCryptOpenStorageProvider, NCryptSetProperty, NCryptSignHash,
};

use crate::wide;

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
    let mut handle: NCRYPT_PROV_HANDLE = 0;
    let name = wide(storage.provider());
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

fn der(tag: u8, content: &[u8]) -> Vec<u8> {
    let length = content.len();
    let mut encoded = vec![tag];
    if length < 0x80 {
        encoded.push(length as u8);
    } else {
        let bytes: Vec<u8> = length
            .to_be_bytes()
            .into_iter()
            .skip_while(|b| *b == 0)
            .collect();
        encoded.push(0x80 | bytes.len() as u8);
        encoded.extend(bytes);
    }
    encoded.extend_from_slice(content);
    encoded
}

/// A DER INTEGER from big-endian unsigned bytes.
fn der_integer(value: &[u8]) -> Vec<u8> {
    let zeros = value.iter().take_while(|b| **b == 0).count();
    let trimmed = &value[zeros.min(value.len().saturating_sub(1))..];
    let mut content = Vec::with_capacity(trimmed.len() + 1);
    if trimmed.first().is_some_and(|b| b & 0x80 != 0) {
        content.push(0);
    }
    content.extend_from_slice(trimmed);
    der(0x02, &content)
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

fn sign(key: &Handle, message: &[u8]) -> Result<Vec<u8>, EnrollmentError> {
    let digest = ring::digest::digest(&ring::digest::SHA384, message);
    let group: Vec<u16> = property(key, "Algorithm Group")?
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    let rsa = String::from_utf16_lossy(&group).starts_with("RSA");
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

/// The key of one deployment. The name comes from an id in the saved list.
pub struct CngKeys {
    pub name: String,
}

impl CngKeys {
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
    Box::new(CngKeys { name })
}

impl KeyProvider for CngKeys {
    fn create(
        &self,
        algorithm: KeyAlgorithm,
        protection: KeyProtection,
    ) -> Result<DeviceKey, EnrollmentError> {
        let (storage, security) = match protection {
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
        let storage = Storage::from_reference(&reference).ok_or(EnrollmentError::KeyUnavailable)?;
        sign(&self.open(storage)?, &message)
    }

    fn remove(&self) -> Result<(), EnrollmentError> {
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
