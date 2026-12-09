//! A new Cardholder Unique Identifier (CHUID) on the security key, through
//! libykpiv.
//!
//! Windows keeps what it read from a smart card until the CHUID of the card
//! changes. The YubiKey minidriver also shows no key on a card without a
//! CHUID. So after the app changes a slot, it writes a CHUID with a new random
//! card ID, and Windows reads the slots again. ykcs11 cannot write the CHUID.

use std::ffi::{CString, c_char, c_int, c_void};

use enrollment_core::EnrollmentError;
use libloading::{Library, Symbol};

/// The libykpiv library of yubico-piv-tool. ykcs11 loads it from the same
/// folder, so Windows finds the loaded module by its name.
const LIBRARY: &str = "libykpiv.dll";
/// The default PIV management key.
const DEFAULT_KEY: [u8; 24] = [
    1, 2, 3, 4, 5, 6, 7, 8, 1, 2, 3, 4, 5, 6, 7, 8, 1, 2, 3, 4, 5, 6, 7, 8,
];

/// `ykpiv_mgm` of ykpiv.h.
#[repr(C, packed)]
struct Mgm {
    len: usize,
    data: [u8; 32],
}

type State = *mut c_void;

/// A connected libykpiv state. `ykpiv_done` disconnects and frees it.
struct Session<'a> {
    library: &'a Library,
    state: State,
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        if let Ok(done) = unsafe {
            self.library
                .get::<unsafe extern "C" fn(State) -> c_int>(b"ykpiv_done")
        } {
            unsafe { done(self.state) };
        }
    }
}

fn ok(rc: c_int) -> Result<(), EnrollmentError> {
    if rc == 0 {
        Ok(())
    } else {
        Err(EnrollmentError::KeyUnavailable)
    }
}

impl Session<'_> {
    fn function<T>(&self, name: &[u8]) -> Result<Symbol<'_, T>, EnrollmentError> {
        unsafe { self.library.get(name) }.map_err(|_| EnrollmentError::HardwareUnavailable)
    }

    fn serial(&self) -> Result<String, EnrollmentError> {
        let get =
            self.function::<unsafe extern "C" fn(State, *mut u32) -> c_int>(b"ykpiv_get_serial")?;
        let mut serial = 0;
        ok(unsafe { get(self.state, &mut serial) })?;
        Ok(serial.to_string())
    }

    fn authenticate(&self, key: &[u8]) -> Result<(), EnrollmentError> {
        let authenticate = self
            .function::<unsafe extern "C" fn(State, *const u8, usize) -> c_int>(
                b"ykpiv_authenticate2",
            )?;
        ok(unsafe { authenticate(self.state, key.as_ptr(), key.len()) })
    }

    /// Authenticate with the management key that the card keeps behind the PIN.
    fn authenticate_with_pin(&self, pin: &str) -> Result<(), EnrollmentError> {
        let verify = self
            .function::<unsafe extern "C" fn(State, *const c_char, *mut c_int) -> c_int>(
                b"ykpiv_verify",
            )?;
        let protected = self.function::<unsafe extern "C" fn(State, *mut Mgm) -> c_int>(
            b"ykpiv_util_get_protected_mgm",
        )?;
        let pin = CString::new(pin).map_err(|_| EnrollmentError::KeyUnavailable)?;
        let mut tries = 0;
        ok(unsafe { verify(self.state, pin.as_ptr(), &mut tries) })?;
        let mut mgm = Mgm {
            len: 0,
            data: [0; 32],
        };
        let result = ok(unsafe { protected(self.state, &mut mgm) }).and_then(|()| {
            let length = mgm.len;
            self.authenticate(
                mgm.data
                    .get(..length)
                    .ok_or(EnrollmentError::KeyUnavailable)?,
            )
        });
        // Wipe the management key. A volatile write is not optimized away.
        unsafe {
            std::ptr::write_volatile(
                &raw mut mgm,
                Mgm {
                    len: 0,
                    data: [0; 32],
                },
            );
        }
        result
    }
}

/// Write a CHUID with a new random card ID on the card with this serial
/// number. The PIN is the one that the card took in this app session, for a
/// management key that the card keeps behind the PIN.
pub fn renew(serial: &str, pin: Option<&str>) -> Result<(), EnrollmentError> {
    let library =
        unsafe { Library::new(LIBRARY) }.map_err(|_| EnrollmentError::HardwareUnavailable)?;
    let init =
        unsafe { library.get::<unsafe extern "C" fn(*mut State, c_int) -> c_int>(b"ykpiv_init") }
            .map_err(|_| EnrollmentError::HardwareUnavailable)?;
    let mut state: State = std::ptr::null_mut();
    ok(unsafe { init(&mut state, 0) })?;
    let session = Session {
        library: &library,
        state,
    };
    let connect = session
        .function::<unsafe extern "C" fn(State, *const c_char) -> c_int>(b"ykpiv_connect")?;
    // shortcut: the first YubiKey reader only, as ykcs11 uses the first token; support several security keys if users need that.
    ok(unsafe { connect(session.state, std::ptr::null()) })?;
    if session.serial()? != serial {
        return Err(EnrollmentError::KeyUnavailable);
    }
    if session.authenticate(&DEFAULT_KEY).is_err() {
        session.authenticate_with_pin(pin.ok_or(EnrollmentError::KeyUnavailable)?)?;
    }
    let set_cardid = session
        .function::<unsafe extern "C" fn(State, *const u8) -> c_int>(b"ykpiv_util_set_cardid")?;
    // A null card ID makes libykpiv choose a random one.
    ok(unsafe { set_cardid(session.state, std::ptr::null()) })
}

#[cfg(test)]
mod tests {
    /// This test needs a YubiKey and its PIN, which it asks for in the PIN
    /// dialog. It writes a new CHUID.
    #[test]
    #[ignore]
    fn a_new_chuid_needs_the_pin_only_for_a_protected_management_key() {
        let serial = crate::piv::with(|card| Ok(card.serial().to_owned())).expect("card");
        crate::piv::forget();
        let pin = crate::pin::ask("Test: enter the PIN of your security key.");
        super::renew(&serial, pin.as_deref()).expect("renew");
    }
}
