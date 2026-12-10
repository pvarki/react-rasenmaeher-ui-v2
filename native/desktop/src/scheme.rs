//! The `odenroll:` link scheme. Deployments hand a sign-in to the app with an
//! `odenroll://auth?url=` link.
//!
//! On Windows, the app writes the handler for the current user at each start,
//! so the handler always names the current program file. Browsers on Windows
//! 11 26H2 also need the app in `RegisteredApplications` with its capabilities.
//!
//! On macOS, the `Info.plist` of the app bundle names the scheme, and the
//! shell gets each link as an event.
//!
//! On Linux, the app writes a desktop entry for the scheme at each start, so
//! the entry always names the current program file, and makes it the default
//! handler of the scheme.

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

/// A program path as the first argument of a desktop entry `Exec` key. The path
/// is quoted only if it needs quotes: the generic mode of xdg-open does not
/// remove them.
#[cfg(target_os = "linux")]
fn exec_argument(path: &str) -> String {
    const RESERVED: &str = " \t\n\"'\\><~|&;$*?#()`";
    let mut quoted = String::new();
    for character in path.chars() {
        match character {
            // The Exec rules escape these with a backslash, and the string rules
            // then double each backslash.
            '"' | '`' | '$' => quoted.extend(['\\', '\\', character]),
            '\\' => quoted.push_str("\\\\\\\\"),
            '%' => quoted.push_str("%%"),
            _ => quoted.push(character),
        }
    }
    if path.chars().any(|character| RESERVED.contains(character)) {
        format!("\"{quoted}\"")
    } else {
        quoted
    }
}

/// Make this program the handler of `odenroll:` links for the current user.
#[cfg(target_os = "linux")]
pub fn register() -> Result<(), u32> {
    const ENTRY: &str = "fi.opendefence.enroll.rmapi.odenroll.desktop";
    // An AppImage runs from a temporary mount. The file to start is the AppImage.
    let program = std::env::var_os("APPIMAGE")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::current_exe().ok())
        .ok_or(0u32)?;
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| std::path::Path::new(&home).join(".local/share"))
        })
        .ok_or(0u32)?;
    let folder = data.join("applications");
    let program = exec_argument(&program.display().to_string());
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=OpenDefence\nExec={program} %u\n\
         NoDisplay=true\nMimeType=x-scheme-handler/{SCHEME};\n"
    );
    std::fs::create_dir_all(&folder)
        .and_then(|()| std::fs::write(folder.join(ENTRY), entry))
        .map_err(|error| error.raw_os_error().unwrap_or(0) as u32)?;
    let status = std::process::Command::new("xdg-mime")
        .args(["default", ENTRY, &format!("x-scheme-handler/{SCHEME}")])
        .status()
        .map_err(|error| error.raw_os_error().unwrap_or(0) as u32)?;
    if status.success() {
        Ok(())
    } else {
        Err(status.code().unwrap_or(0) as u32)
    }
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

#[cfg(all(test, target_os = "linux"))]
mod tests {
    #[test]
    fn a_program_path_is_quoted_for_a_desktop_entry_only_if_needed() {
        assert_eq!(super::exec_argument("/opt/od/app"), "/opt/od/app");
        assert_eq!(super::exec_argument("/opt/a b/app"), r#""/opt/a b/app""#);
        assert_eq!(
            super::exec_argument(r#"/x/"$`%\"#),
            r#""/x/\\"\\$\\`%%\\\\""#
        );
        assert_eq!(super::exec_argument("/x/100%"), "/x/100%%");
    }
}
