//! Keys in the TPM through tpm2-pkcs11.
//!
//! The app keeps its keys in a token of its own. WebKitGTK signs the TLS
//! handshake in its network process, so that process must reach the key too:
//! it opens the key with a PKCS#11 URI. A TPM key counts as a TEE key, as on
//! Windows.
//!
//! The token PIN is in a file that only the user can read. The PIN does not
//! protect the keys from the user's own programs, as the key blob of the Secure
//! Enclave on macOS does not: the keys cannot leave the TPM of this computer.

use std::{
    fs,
    io::Write as _,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use cryptoki::{
    context::Pkcs11,
    error::{Error, RvError},
    mechanism::{
        Mechanism, MechanismType,
        rsa::{PkcsMgfType, PkcsOaepParams, PkcsOaepSource},
    },
    object::{Attribute, AttributeType, ObjectClass},
    session::{Session, UserType},
    slot::Slot,
    types::AuthPin,
};
use enrollment_core::{EnrollmentError, KeyAlgorithm};

use crate::p11::{self, hex, random, unavailable};

/// The tpm2-pkcs11 library. p11-kit also gives it to the WebKit network process.
const MODULE: &str = "libtpm2_pkcs11.so.1";
/// The file with the token label and the PIN, in the state folder.
const PIN_FILE: &str = "token.pin";
/// The key that protects the state files.
pub const STATE_KEY: &str = "opendefence-state";
static CONTEXT: OnceLock<Option<Pkcs11>> = OnceLock::new();
static DIRECTORY: OnceLock<PathBuf> = OnceLock::new();
/// One logged-in session for the whole app. Each new session loads the keys into
/// the TPM again, and a TPM has room for a few loaded objects only.
static OPEN: Mutex<Option<Token>> = Mutex::new(None);

/// Run work with the token of the app. The first call opens the token, and makes
/// it in a free slot if the app has none. A failure closes the session, so the
/// next call opens a new one.
pub fn with<T>(
    work: impl FnOnce(&Token) -> Result<T, EnrollmentError>,
) -> Result<T, EnrollmentError> {
    let mut open = OPEN.lock().map_err(|_| EnrollmentError::NativeFailure)?;
    if open.is_none() {
        *open = Some(Token::open()?);
    }
    let token = open.as_ref().ok_or(EnrollmentError::NativeFailure)?;
    let result = work(token);
    if result.is_err() {
        *open = None;
    }
    result
}

/// Name the state folder. Call this once, before the first key operation.
pub fn configure(directory: &Path) {
    let _ = DIRECTORY.set(directory.to_owned());
}

/// The state folder that [`configure`] named.
pub fn directory() -> Result<&'static Path, EnrollmentError> {
    DIRECTORY
        .get()
        .map(PathBuf::as_path)
        .ok_or(EnrollmentError::NativeFailure)
}

fn context() -> Result<&'static Pkcs11, EnrollmentError> {
    CONTEXT
        .get_or_init(|| {
            make_store();
            p11::load(MODULE)
        })
        .as_ref()
        .ok_or(EnrollmentError::HardwareUnavailable)
}

/// Ubuntu's tpm2-pkcs11 1.9.1 cannot make its store, but it accepts an empty
/// store file in a folder that it searches, and adds the tables to it.
fn make_store() {
    const FILE: &str = "tpm2_pkcs11.sqlite3";
    if std::env::var_os("TPM2_PKCS11_STORE").is_some() {
        return;
    }
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return;
    };
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/share"));
    let folder = data.join("tpm2-pkcs11");
    let searched = [
        PathBuf::from("/etc/tpm2_pkcs11"),
        folder.clone(),
        home.join(".tpm2_pkcs11"),
    ];
    if searched.iter().any(|path| path.join(FILE).exists()) {
        return;
    }
    // Other builds do not search this folder, and make their own store.
    let _ = fs::create_dir_all(&folder);
    let _ = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(folder.join(FILE));
}

/// The token of the app, with a session where the user is logged in.
pub struct Token {
    session: Session,
    label: String,
    pin: String,
}

impl Token {
    fn open() -> Result<Self, EnrollmentError> {
        let context = context()?;
        let path = DIRECTORY
            .get()
            .ok_or(EnrollmentError::NativeFailure)?
            .join(PIN_FILE);
        let saved = fs::read_to_string(&path).ok().and_then(|text| {
            let (label, pin) = text.trim().split_once('\n')?;
            Some((label.to_owned(), pin.to_owned()))
        });
        let slots = context.get_all_slots().map_err(unavailable)?;
        let label_of = |slot: Slot| {
            context
                .get_token_info(slot)
                .ok()
                .map(|info| (info.label().trim().to_owned(), info.token_initialized()))
        };
        let had_pin_file = saved.is_some();
        let found = saved.and_then(|(label, pin)| {
            let slot = slots
                .iter()
                .copied()
                .find(|slot| label_of(*slot).is_some_and(|(name, _)| name == label))?;
            Some((slot, label, pin))
        });
        let (slot, label, pin) = match found {
            Some(found) => found,
            // The token can be missing only for now, as when the TPM is full. A new
            // token would overwrite its PIN, and the state that its key protects is lost.
            None if had_pin_file => return Err(EnrollmentError::HardwareUnavailable),
            // A token without its PIN file is of no use. The app makes a new one.
            None => {
                let slot = slots
                    .iter()
                    .copied()
                    .find(|slot| label_of(*slot).is_some_and(|(_, initialized)| !initialized))
                    .ok_or(EnrollmentError::HardwareUnavailable)?;
                let label = format!("OpenDefence-{}", hex(&random(4)?));
                let pin = hex(&random(16)?);
                let secret = AuthPin::new(pin.clone());
                context
                    .init_token(slot, &secret, &label)
                    .map_err(unavailable)?;
                let session = context.open_rw_session(slot).map_err(unavailable)?;
                session
                    .login(UserType::So, Some(&secret))
                    .map_err(unavailable)?;
                session.init_pin(&secret).map_err(unavailable)?;
                let _ = session.logout();
                fs::OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(true)
                    .mode(0o600)
                    .open(&path)
                    .and_then(|mut file| {
                        file.write_all(format!("{label}\n{pin}\n").as_bytes())?;
                        file.sync_all()
                    })
                    .map_err(|_| EnrollmentError::StorageUnavailable)?;
                (slot, label, pin)
            }
        };
        let session = context.open_rw_session(slot).map_err(unavailable)?;
        match session.login(UserType::User, Some(&AuthPin::new(pin.clone()))) {
            Ok(()) | Err(Error::Pkcs11(RvError::UserAlreadyLoggedIn, _)) => {}
            Err(_) => return Err(EnrollmentError::KeyUnavailable),
        }
        Ok(Self {
            session,
            label,
            pin,
        })
    }

    fn find(
        &self,
        class: ObjectClass,
        attribute: Attribute,
    ) -> Option<cryptoki::object::ObjectHandle> {
        p11::find(&self.session, class, attribute)
    }

    /// Make a key pair with this label. Return its id.
    pub fn generate(
        &self,
        label: &str,
        algorithm: KeyAlgorithm,
        decrypt: bool,
    ) -> Result<Vec<u8>, EnrollmentError> {
        let id = random(16)?;
        let common = [
            Attribute::Token(true),
            Attribute::Label(label.as_bytes().to_vec()),
            Attribute::Id(id.clone()),
        ];
        let usage = if decrypt {
            Attribute::Decrypt(true)
        } else {
            Attribute::Sign(true)
        };
        let (mechanism, public, private) = p11::key_pair(algorithm, &common, usage);
        let (_, key) = self
            .session
            .generate_key_pair(&mechanism, &public, &private)
            .map_err(unavailable)?;
        // tpm2-pkcs11 returns the old objects when the TPM makes a key that the
        // token has already, as swtpm can. They are not this key: keep them.
        let made = self
            .session
            .get_attributes(key, &[AttributeType::Label, AttributeType::Id])
            .map_err(unavailable)?;
        if made
            != [
                Attribute::Label(label.as_bytes().to_vec()),
                Attribute::Id(id.clone()),
            ]
        {
            return Err(EnrollmentError::HardwareUnavailable);
        }
        Ok(id)
    }

    /// A PKCS#1 RSAPublicKey or an uncompressed EC point.
    pub fn public_key(&self, id: &[u8]) -> Result<Vec<u8>, EnrollmentError> {
        p11::public_key(&self.session, id)
    }

    /// Sign with SHA-384.
    pub fn sign(&self, id: &[u8], message: &[u8]) -> Result<Vec<u8>, EnrollmentError> {
        p11::sign(&self.session, id, message)
    }

    fn oaep() -> Mechanism<'static> {
        Mechanism::RsaPkcsOaep(PkcsOaepParams::new(
            MechanismType::SHA256,
            PkcsMgfType::MGF1_SHA256,
            PkcsOaepSource::empty(),
        ))
    }

    /// Encrypt a short secret with the public key of the pair with this label.
    pub fn wrap(&self, label: &str, secret: &[u8]) -> Result<Vec<u8>, EnrollmentError> {
        let key = self
            .find(
                ObjectClass::PUBLIC_KEY,
                Attribute::Label(label.as_bytes().to_vec()),
            )
            .ok_or(EnrollmentError::KeyUnavailable)?;
        self.session
            .encrypt(&Self::oaep(), key, secret)
            .map_err(|_| EnrollmentError::KeyUnavailable)
    }

    /// Decrypt a secret that [`Token::wrap`] encrypted.
    pub fn unwrap(&self, label: &str, wrapped: &[u8]) -> Result<Vec<u8>, EnrollmentError> {
        let key = self
            .find(
                ObjectClass::PRIVATE_KEY,
                Attribute::Label(label.as_bytes().to_vec()),
            )
            .ok_or(EnrollmentError::KeyUnavailable)?;
        self.session
            .decrypt(&Self::oaep(), key, wrapped)
            .map_err(|_| EnrollmentError::KeyUnavailable)
    }

    /// Remove every object with this label.
    pub fn remove(&self, label: &str) -> Result<(), EnrollmentError> {
        for object in p11::matching(
            &self.session,
            &[Attribute::Label(label.as_bytes().to_vec())],
        )? {
            self.session
                .destroy_object(object)
                .map_err(|_| EnrollmentError::KeyUnavailable)?;
        }
        Ok(())
    }

    /// The PKCS#11 URI of a private key, for the WebKit network process.
    pub fn key_uri(&self, id: &[u8]) -> String {
        let id = p11::uri_id(id);
        format!(
            "pkcs11:token={};id={id};type=private?pin-value={}",
            self.label, self.pin
        )
    }
}
