//! The `odenroll:` link scheme. Deployments hand a sign-in to the app with an
//! `odenroll://auth?url=` link.
//!
//! On Windows, the app writes the handler for the current user at each start,
//! so the handler always names the current program file. Browsers on Windows
//! 11 26H2 also need the app in `RegisteredApplications` with its capabilities.
//!
//! On macOS, the `Info.plist` of the app bundle names the scheme, and the
//! shell gets each link as an event.

#[cfg(windows)]
use std::ptr;

#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::ERROR_SUCCESS,
    System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
        RegCreateKeyExW, RegSetValueExW,
    },
};

#[cfg(windows)]
use crate::wide;

pub const SCHEME: &str = "odenroll";
#[cfg(windows)]
const PROG_ID: &str = "OpenDefence.odenroll";
#[cfg(windows)]
const CAPABILITIES: &str = r"Software\OpenDefence\Capabilities";

#[cfg(windows)]
/// Set string values in a key under `HKEY_CURRENT_USER`. An empty name sets the default value.
fn set(path: &str, values: &[(&str, &str)]) -> Result<(), u32> {
    let mut key: HKEY = ptr::null_mut();
    let path = wide(path);
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            path.as_ptr(),
            0,
            ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            ptr::null(),
            &mut key,
            ptr::null_mut(),
        )
    };
    if status != ERROR_SUCCESS {
        return Err(status);
    }
    let mut result = Ok(());
    for (name, value) in values {
        let name = (!name.is_empty()).then(|| wide(name));
        let value = wide(value);
        let status = unsafe {
            RegSetValueExW(
                key,
                name.as_ref().map_or(ptr::null(), |name| name.as_ptr()),
                0,
                REG_SZ,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            )
        };
        if status != ERROR_SUCCESS {
            result = Err(status);
        }
    }
    unsafe { RegCloseKey(key) };
    result
}

/// macOS reads the scheme from the app bundle.
#[cfg(target_os = "macos")]
pub fn register() -> Result<(), u32> {
    Ok(())
}

/// Make this program the handler of `odenroll:` links for the current user.
#[cfg(windows)]
pub fn register() -> Result<(), u32> {
    let program = std::env::current_exe()
        .map_err(|_| 0u32)?
        .display()
        .to_string();
    let command = format!("\"{program}\" \"%1\"");
    let icon = format!("\"{program}\",0");
    for class in [SCHEME, PROG_ID] {
        let root = format!(r"Software\Classes\{class}");
        set(
            &root,
            &[("", "URL:OpenDefence sign-in"), ("URL Protocol", "")],
        )?;
        set(&format!(r"{root}\DefaultIcon"), &[("", &icon)])?;
        set(&format!(r"{root}\shell\open\command"), &[("", &command)])?;
    }
    set(
        CAPABILITIES,
        &[
            ("ApplicationName", "OpenDefence"),
            (
                "ApplicationDescription",
                "Device certificates for OpenDefence deployments",
            ),
        ],
    )?;
    set(
        &format!(r"{CAPABILITIES}\URLAssociations"),
        &[(SCHEME, PROG_ID)],
    )?;
    set(
        r"Software\RegisteredApplications",
        &[("OpenDefence", CAPABILITIES)],
    )
}

/// The `odenroll:` links in the command line arguments.
pub fn links(args: impl IntoIterator<Item = String>) -> Vec<String> {
    args.into_iter()
        .filter(|arg| {
            arg.get(..SCHEME.len() + 1)
                .is_some_and(|start| start.eq_ignore_ascii_case(&format!("{SCHEME}:")))
        })
        .collect()
}
