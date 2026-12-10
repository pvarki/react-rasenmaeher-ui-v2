mod certificate;
mod identity;
mod invite;
mod profiles;

pub use certificate::*;
pub use identity::*;
pub use invite::*;
pub use profiles::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum EnrollmentError {
    #[error("Enter a valid HTTPS deployment URL and invite code.")]
    InvalidInvite,
    #[error("The certificate name is not valid.")]
    InvalidCommonName,
    #[error("The app could not verify how this device stores its key.")]
    HardwareUnavailable,
    #[error("The app cannot use the device key. Unlock the device and try again.")]
    KeyUnavailable,
    #[error("The certificate does not match this enrollment or its trusted issuer.")]
    InvalidCertificate,
    #[error("The app could not complete a device operation.")]
    NativeFailure,
    #[error("Another enrollment operation is in progress.")]
    Busy,
    #[error("Remove the current enrollment before you start a new one.")]
    ActiveEnrollment,
    #[error("The app cannot read or save the protected enrollment state.")]
    StorageUnavailable,
    #[error("This sign-in link is not for an enrolled deployment.")]
    InvalidSignInLink,
}

uniffi::setup_scaffolding!();

#[uniffi::export]
pub fn enrollment_error_message(error: EnrollmentError) -> String {
    error.to_string()
}

#[uniffi::export(callback_interface)]
pub trait StateStorage: Send + Sync {
    fn read(&self) -> Result<Option<Vec<u8>>, EnrollmentError>;
    /// Atomically replace the protected state.
    fn write(&self, data: Vec<u8>) -> Result<(), EnrollmentError>;
    fn remove(&self) -> Result<(), EnrollmentError>;
}
