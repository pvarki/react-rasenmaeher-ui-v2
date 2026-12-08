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
    fmt::Write as _,
    fs,
    io::Write as _,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use cryptoki::{
    context::{CInitializeArgs, Pkcs11},
    error::{Error, RvError},
    mechanism::{
        Mechanism, MechanismType,
        rsa::{PkcsMgfType, PkcsOaepParams, PkcsOaepSource},
    },
    object::{Attribute, AttributeType, ObjectClass, ObjectHandle},
    session::{Session, UserType},
    slot::Slot,
    types::AuthPin,
};
use enrollment_core::{EnrollmentError, KeyAlgorithm};
use ring::rand::{SecureRandom, SystemRandom};

use crate::der::{der, der_integer};

/// The tpm2-pkcs11 library. p11-kit also gives it to the WebKit network process.
const MODULE: &str = "libtpm2_pkcs11.so.1";
/// The file with the token label and the PIN, in the state folder.
const PIN_FILE: &str = "token.pin";
/// The key that protects the state files.
pub const STATE_KEY: &str = "opendefence-state";
/// The DER OID of the P-384 curve.
const P384: [u8; 7] = [0x06, 0x05, 0x2b, 0x81, 0x04, 0x00, 0x22];
/// The DigestInfo prefix of a SHA-384 digest, for RSA PKCS#1 v1.5 signatures.
const SHA384_INFO: [u8; 19] = [
    0x30, 0x41, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x02, 0x05,
    0x00, 0x04, 0x30,
];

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

fn unavailable<T>(_: T) -> EnrollmentError {
    EnrollmentError::HardwareUnavailable
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

fn random(length: usize) -> Result<Vec<u8>, EnrollmentError> {
    let mut bytes = vec![0; length];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| EnrollmentError::NativeFailure)?;
    Ok(bytes)
}

fn context() -> Result<&'static Pkcs11, EnrollmentError> {
    CONTEXT
        .get_or_init(|| {
            let context = Pkcs11::new(MODULE).ok()?;
            context.initialize(CInitializeArgs::OsThreads).ok()?;
            Some(context)
        })
        .as_ref()
        .ok_or(EnrollmentError::HardwareUnavailable)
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
        let found = saved.and_then(|(label, pin)| {
            let slot = slots
                .iter()
                .copied()
                .find(|slot| label_of(*slot).is_some_and(|(name, _)| name == label))?;
            Some((slot, label, pin))
        });
        let (slot, label, pin) = match found {
            Some(found) => found,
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

    /// The objects that have all these attributes. tpm2-pkcs11 1.9 can return
    /// objects that do not match the template, so each one is checked again.
    fn matching(&self, template: &[Attribute]) -> Result<Vec<ObjectHandle>, EnrollmentError> {
        let types: Vec<AttributeType> = template.iter().map(Attribute::attribute_type).collect();
        let objects = self
            .session
            .find_objects(template)
            .map_err(|_| EnrollmentError::KeyUnavailable)?;
        Ok(objects
            .into_iter()
            .filter(|object| {
                self.session
                    .get_attributes(*object, &types)
                    .is_ok_and(|values| template.iter().all(|wanted| values.contains(wanted)))
            })
            .collect())
    }

    fn find(&self, class: ObjectClass, attribute: Attribute) -> Option<ObjectHandle> {
        self.matching(&[Attribute::Class(class), attribute])
            .ok()?
            .into_iter()
            .next()
    }

    fn private_key(&self, id: &[u8]) -> Result<ObjectHandle, EnrollmentError> {
        self.find(ObjectClass::PRIVATE_KEY, Attribute::Id(id.to_vec()))
            .ok_or(EnrollmentError::KeyUnavailable)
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
        let (mechanism, mut public) = match algorithm {
            KeyAlgorithm::EcdsaP384 => (
                Mechanism::EccKeyPairGen,
                vec![Attribute::EcParams(P384.to_vec())],
            ),
            KeyAlgorithm::Rsa4096 | KeyAlgorithm::Rsa2048 => (
                Mechanism::RsaPkcsKeyPairGen,
                vec![
                    Attribute::ModulusBits(
                        if algorithm == KeyAlgorithm::Rsa4096 {
                            4096
                        } else {
                            2048
                        }
                        .into(),
                    ),
                    Attribute::PublicExponent(vec![1, 0, 1]),
                ],
            ),
        };
        public.extend(common.clone());
        // tpm2-pkcs11 sets the other usage attributes from the TPM key type.
        let mut private = vec![
            Attribute::Private(true),
            Attribute::Sensitive(true),
            Attribute::Extractable(false),
            if decrypt {
                Attribute::Decrypt(true)
            } else {
                Attribute::Sign(true)
            },
        ];
        private.extend(common);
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
        let key = self
            .find(ObjectClass::PUBLIC_KEY, Attribute::Id(id.to_vec()))
            .ok_or(EnrollmentError::KeyUnavailable)?;
        let attributes = self
            .session
            .get_attributes(
                key,
                &[
                    AttributeType::EcPoint,
                    AttributeType::Modulus,
                    AttributeType::PublicExponent,
                ],
            )
            .map_err(|_| EnrollmentError::KeyUnavailable)?;
        let (mut point, mut modulus, mut exponent) = (None, None, None);
        for attribute in attributes {
            match attribute {
                Attribute::EcPoint(value) => point = Some(value),
                Attribute::Modulus(value) => modulus = Some(value),
                Attribute::PublicExponent(value) => exponent = Some(value),
                _ => {}
            }
        }
        if let (Some(n), Some(e)) = (modulus, exponent) {
            return Ok(der(0x30, &[der_integer(&n), der_integer(&e)].concat()));
        }
        // CKA_EC_POINT is the 97-byte P-384 point in a DER OCTET STRING: 04 61 04 X Y.
        let point = point.ok_or(EnrollmentError::KeyUnavailable)?;
        match point.as_slice() {
            [0x04, 0x61, rest @ ..] if rest.len() == 97 => Ok(rest.to_vec()),
            _ => Err(EnrollmentError::KeyUnavailable),
        }
    }

    /// Sign with SHA-384. Return an ASN.1 DER ECDSA signature or an RSA PKCS#1
    /// v1.5 signature.
    pub fn sign(&self, id: &[u8], message: &[u8]) -> Result<Vec<u8>, EnrollmentError> {
        let key = self.private_key(id)?;
        let digest = ring::digest::digest(&ring::digest::SHA384, message);
        let rsa = self
            .session
            .get_attributes(key, &[AttributeType::KeyType])
            .ok()
            .and_then(|attributes| attributes.into_iter().next())
            .is_some_and(|attribute| {
                matches!(attribute, Attribute::KeyType(kind) if kind == cryptoki::object::KeyType::RSA)
            });
        if rsa {
            let info = [&SHA384_INFO[..], digest.as_ref()].concat();
            return self
                .session
                .sign(&Mechanism::RsaPkcs, key, &info)
                .map_err(|_| EnrollmentError::KeyUnavailable);
        }
        let signature = self
            .session
            .sign(&Mechanism::Ecdsa, key, digest.as_ref())
            .map_err(|_| EnrollmentError::KeyUnavailable)?;
        // PKCS#11 returns r || s.
        let (r, s) = signature.split_at(signature.len() / 2);
        Ok(der(0x30, &[der_integer(r), der_integer(s)].concat()))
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
        for object in self.matching(&[Attribute::Label(label.as_bytes().to_vec())])? {
            self.session
                .destroy_object(object)
                .map_err(|_| EnrollmentError::KeyUnavailable)?;
        }
        Ok(())
    }

    /// The PKCS#11 URI of a private key, for the WebKit network process.
    pub fn key_uri(&self, id: &[u8]) -> String {
        let id: String = id.iter().fold(String::new(), |mut text, byte| {
            let _ = write!(text, "%{byte:02x}");
            text
        });
        format!(
            "pkcs11:token={};id={id};type=private?pin-value={}",
            self.label, self.pin
        )
    }
}
