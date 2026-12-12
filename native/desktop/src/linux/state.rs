//! Protected state files. An AES-256-GCM key encrypts each file, so only this
//! computer can read the files, as on Windows and macOS.
//!
//! An RSA key in the TPM protects the AES key, as the Secure Enclave key does
//! on macOS. On a computer without a TPM, the desktop keyring (Secret Service)
//! keeps the AES key. With neither, the app saves no state.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
};

use enrollment_core::{EnrollmentError, KeyAlgorithm, StateStorage};
use ring::{
    aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey},
    rand::{SecureRandom, SystemRandom},
};

use crate::tpm::{self, STATE_KEY};

pub struct ProtectedFile(pub PathBuf);

/// The AES key, encrypted by the TPM. The file is not a secret: only the TPM of
/// this computer can decrypt it.
const KEY_FILE: &str = "seal.key";
const KEYRING_SERVICE: &str = "fi.opendefence.enroll.rmapi";
static KEY: Mutex<Option<[u8; 32]>> = Mutex::new(None);

fn storage<T>(_: T) -> EnrollmentError {
    EnrollmentError::StorageUnavailable
}

fn replace(path: &Path, data: &[u8]) -> Result<(), EnrollmentError> {
    let temporary = path.with_extension("tmp");
    fs::File::create(&temporary)
        .and_then(|mut file| file.write_all(data).and_then(|()| file.sync_all()))
        .and_then(|()| fs::rename(&temporary, path))
        .map_err(storage)
}

fn keyring(directory: &Path) -> Result<keyring::Entry, EnrollmentError> {
    keyring::Entry::new(KEYRING_SERVICE, &directory.display().to_string()).map_err(storage)
}

/// Make a new AES key and keep it in the TPM or, without a TPM, in the keyring.
fn create(directory: &Path) -> Result<[u8; 32], EnrollmentError> {
    let mut key = [0; 32];
    SystemRandom::new().fill(&mut key).map_err(storage)?;
    let in_tpm = tpm::with(|token| {
        token.remove(STATE_KEY)?;
        token.generate(STATE_KEY, KeyAlgorithm::Rsa2048, true)?;
        let wrapped = token.wrap(STATE_KEY, &key)?;
        // Check the round trip before the AES key protects any file.
        if token.unwrap(STATE_KEY, &wrapped)? != key {
            return Err(EnrollmentError::KeyUnavailable);
        }
        replace(&directory.join(KEY_FILE), &wrapped)
    });
    if in_tpm.is_err() {
        keyring(directory)?.set_secret(&key).map_err(storage)?;
    }
    Ok(key)
}

impl ProtectedFile {
    /// The AES key for the folder of this file. The first call makes the key.
    fn key(&self) -> Result<LessSafeKey, EnrollmentError> {
        let mut saved = KEY.lock().map_err(storage)?;
        let key = match *saved {
            Some(key) => key,
            None => {
                let directory = self.0.parent().ok_or(EnrollmentError::StorageUnavailable)?;
                let key = match fs::read(directory.join(KEY_FILE)) {
                    Ok(wrapped) => {
                        tpm::with(|token| token.unwrap(STATE_KEY, &wrapped)).map_err(storage)?
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        match keyring(directory)?.get_secret() {
                            Ok(key) => key,
                            // A new key cannot read the files that are there.
                            Err(_) if sealed_files(directory)? => {
                                return Err(EnrollmentError::StorageUnavailable);
                            }
                            Err(_) => create(directory)?.to_vec(),
                        }
                    }
                    Err(_) => return Err(EnrollmentError::StorageUnavailable),
                };
                let key: [u8; 32] = key.try_into().map_err(storage)?;
                *saved = Some(key);
                key
            }
        };
        Ok(LessSafeKey::new(
            UnboundKey::new(&AES_256_GCM, &key).map_err(storage)?,
        ))
    }

    /// The file name binds the sealed data to this file.
    fn aad(&self) -> Vec<u8> {
        self.0
            .file_name()
            .map(|name| name.as_encoded_bytes().to_vec())
            .unwrap_or_default()
    }
}

fn sealed_files(directory: &Path) -> Result<bool, EnrollmentError> {
    Ok(fs::read_dir(directory)
        .map_err(storage)?
        .filter_map(Result::ok)
        .any(|entry| entry.path().extension().is_some_and(|ext| ext == "bin")))
}

impl StateStorage for ProtectedFile {
    fn read(&self) -> Result<Option<Vec<u8>>, EnrollmentError> {
        let sealed = match fs::read(&self.0) {
            Ok(data) => data,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(EnrollmentError::StorageUnavailable),
        };
        if sealed.len() < NONCE_LEN {
            return Err(EnrollmentError::StorageUnavailable);
        }
        let (nonce, data) = sealed.split_at(NONCE_LEN);
        let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(storage)?;
        let mut data = data.to_vec();
        let plain = self
            .key()?
            .open_in_place(nonce, Aad::from(self.aad()), &mut data)
            .map_err(storage)?;
        Ok(Some(plain.to_vec()))
    }

    fn write(&self, mut data: Vec<u8>) -> Result<(), EnrollmentError> {
        let key = self.key()?;
        let mut nonce = [0; NONCE_LEN];
        SystemRandom::new().fill(&mut nonce).map_err(storage)?;
        key.seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(self.aad()),
            &mut data,
        )
        .map_err(storage)?;
        replace(&self.0, &[&nonce[..], &data].concat())
    }

    fn remove(&self) -> Result<(), EnrollmentError> {
        match fs::remove_file(&self.0) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(EnrollmentError::StorageUnavailable)
            }
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This test needs a TPM with tpm2-pkcs11, or a desktop keyring.
    #[test]
    fn a_file_keeps_its_data_and_hides_it_on_disk() {
        let directory = std::env::temp_dir().join(format!("od-state-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&directory).expect("directory");
        crate::tpm::configure(&directory);
        let file = ProtectedFile(directory.join("session.bin"));
        assert_eq!(file.read().expect("read"), None);
        file.write(b"secret".to_vec()).expect("write");
        assert_eq!(file.read().expect("read").as_deref(), Some(&b"secret"[..]));
        let on_disk = fs::read(&file.0).expect("file");
        assert!(!on_disk.windows(6).any(|part| part == b"secret"));
        // Sealed data does not open under another file name.
        let other = ProtectedFile(directory.join("identity.bin"));
        fs::write(&other.0, &on_disk).expect("copy");
        assert!(other.read().is_err());
        file.remove().expect("remove");
        assert_eq!(file.read().expect("read"), None);
        let _ = fs::remove_dir_all(&directory);
    }
}
