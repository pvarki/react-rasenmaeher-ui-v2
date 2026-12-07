//! Protected state files. DPAPI encrypts each file for the signed-in Windows
//! user, as the Android Keystore key protects the saved state on Android.

use std::{fs, io::Write, path::PathBuf, ptr};

use enrollment_core::{EnrollmentError, StateStorage};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    },
};

const ENTROPY: &[u8] = b"fi.opendefence.enroll.rmapi";

pub struct ProtectedFile(pub PathBuf);

fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr().cast_mut(),
    }
}

/// Run a DPAPI call and copy its output, which LocalFree releases.
fn dpapi(
    call: impl FnOnce(*const CRYPT_INTEGER_BLOB, *mut CRYPT_INTEGER_BLOB) -> i32,
    input: &[u8],
) -> Result<Vec<u8>, EnrollmentError> {
    let input = blob(input);
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: ptr::null_mut(),
    };
    if call(&input, &mut output) == 0 {
        return Err(EnrollmentError::StorageUnavailable);
    }
    let data =
        unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }.to_vec();
    unsafe { LocalFree(output.pbData.cast()) };
    Ok(data)
}

impl StateStorage for ProtectedFile {
    fn read(&self) -> Result<Option<Vec<u8>>, EnrollmentError> {
        let sealed = match fs::read(&self.0) {
            Ok(data) => data,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(EnrollmentError::StorageUnavailable),
        };
        let entropy = blob(ENTROPY);
        dpapi(
            |input, output| unsafe {
                CryptUnprotectData(
                    input,
                    ptr::null_mut(),
                    &entropy,
                    ptr::null(),
                    ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    output,
                )
            },
            &sealed,
        )
        .map(Some)
    }

    fn write(&self, data: Vec<u8>) -> Result<(), EnrollmentError> {
        let entropy = blob(ENTROPY);
        let sealed = dpapi(
            |input, output| unsafe {
                CryptProtectData(
                    input,
                    ptr::null(),
                    &entropy,
                    ptr::null(),
                    ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    output,
                )
            },
            &data,
        )?;
        let temporary = self.0.with_extension("tmp");
        fs::File::create(&temporary)
            .and_then(|mut file| file.write_all(&sealed).and_then(|()| file.sync_all()))
            .and_then(|()| fs::rename(&temporary, &self.0))
            .map_err(|_| EnrollmentError::StorageUnavailable)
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
