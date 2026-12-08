//! Protected state files. A key in the Secure Enclave encrypts each file, so
//! only this Mac can read the files. This is as DPAPI protects the state on
//! Windows: the files cannot move to another computer.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
};

use enrollment_core::{EnrollmentError, StateStorage};

use super::enclave;

pub struct ProtectedFile(pub PathBuf);

/// The blob of the key that protects the files. The blob is not a secret: only
/// the Secure Enclave of this Mac can use it.
const KEY_FILE: &str = "seal.key";
static KEY_BLOB: Mutex<Option<Vec<u8>>> = Mutex::new(None);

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

impl ProtectedFile {
    /// The key for the folder of this file. The first call makes the key.
    fn key(&self) -> Result<enclave::Object, EnrollmentError> {
        let mut saved = KEY_BLOB.lock().map_err(storage)?;
        if let Some(blob) = saved.as_ref() {
            return enclave::open(blob).map_err(storage);
        }
        let path = self.0.with_file_name(KEY_FILE);
        let (key, blob) = match fs::read(&path) {
            Ok(blob) => (enclave::open(&blob).map_err(storage)?, blob),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let (key, blob) = enclave::create().map_err(storage)?;
                replace(&path, &blob)?;
                (key, blob)
            }
            Err(_) => return Err(EnrollmentError::StorageUnavailable),
        };
        *saved = Some(blob);
        Ok(key)
    }
}

impl StateStorage for ProtectedFile {
    fn read(&self) -> Result<Option<Vec<u8>>, EnrollmentError> {
        let sealed = match fs::read(&self.0) {
            Ok(data) => data,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(EnrollmentError::StorageUnavailable),
        };
        let key = self.key()?;
        enclave::unseal(&key, &sealed).map(Some).map_err(storage)
    }

    fn write(&self, data: Vec<u8>) -> Result<(), EnrollmentError> {
        let key = self.key()?;
        let sealed = enclave::seal(&key, &data).map_err(storage)?;
        replace(&self.0, &sealed)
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

    /// This test needs the Secure Enclave of the Mac that runs it.
    #[test]
    fn a_file_keeps_its_data_and_hides_it_on_disk() {
        let directory = std::env::temp_dir().join(format!("od-state-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&directory).expect("directory");
        let file = ProtectedFile(directory.join("session.bin"));
        assert_eq!(file.read().expect("read"), None);
        file.write(b"secret".to_vec()).expect("write");
        assert_eq!(file.read().expect("read").as_deref(), Some(&b"secret"[..]));
        let on_disk = fs::read(&file.0).expect("file");
        assert!(!on_disk.windows(6).any(|part| part == b"secret"));
        file.remove().expect("remove");
        assert_eq!(file.read().expect("read"), None);
        let _ = fs::remove_dir_all(&directory);
    }
}
