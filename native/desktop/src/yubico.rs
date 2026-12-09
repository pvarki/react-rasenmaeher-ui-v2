//! The Yubico software that a YubiKey needs on Windows: the Yubico PIV Tool
//! (ykcs11 and libykpiv) and the YubiKey Smart Card Minidriver. Both install
//! for the whole computer, so one elevated PowerShell runs both installers.

use std::{mem, ptr};

use base64::{Engine, engine::general_purpose::STANDARD};
use enrollment_core::EnrollmentError;
use windows_sys::Win32::{
    Foundation::{CloseHandle, WAIT_OBJECT_0},
    Security::Credentials::{
        SCARD_SCOPE_USER, SCardEstablishContext, SCardListReadersW, SCardReleaseContext,
    },
    System::{
        Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW},
        Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject},
    },
    UI::{
        Shell::{SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW},
        WindowsAndMessaging::SW_HIDE,
    },
};

use crate::{piv, wide};

/// An installer with the SHA-256 that Yubico publishes for it.
struct Installer {
    url: &'static str,
    sha256: &'static str,
}

// shortcut: pinned versions, update the URLs and hashes when Yubico releases a fix that the app needs.
const PIV_TOOL: Installer = Installer {
    url: "https://developers.yubico.com/yubico-piv-tool/Releases/yubico-piv-tool-2.7.3-win64.msi",
    sha256: "11BA3AE2FEF97DB0E8CC38FB61C84E2473D67E7A9BE732A47DAEDC80D304C379", // pragma: allowlist secret
};
const MINIDRIVER: Installer = Installer {
    url: "https://downloads.yubico.com/support/YubiKey-Minidriver-5.0.4.273-x64.msi",
    sha256: "4C657C148C6DA60127094F8A64345317906A49DF25C3AAD0898C0FEFA6E07FB3", // pragma: allowlist secret
};

/// Whether a YubiKey is plugged in, from the names of the smart card readers.
/// This needs no Yubico software.
fn yubikey_plugged_in() -> bool {
    let mut context = 0;
    if unsafe { SCardEstablishContext(SCARD_SCOPE_USER, ptr::null(), ptr::null(), &mut context) }
        != 0
    {
        return false;
    }
    let mut length = 0;
    let mut names = Vec::new();
    let listed = unsafe {
        SCardListReadersW(context, ptr::null(), ptr::null_mut(), &mut length) == 0 && {
            names.resize(length as usize, 0u16);
            SCardListReadersW(context, ptr::null(), names.as_mut_ptr(), &mut length) == 0
        }
    };
    unsafe { SCardReleaseContext(context) };
    // A list of NUL-terminated names.
    listed
        && names
            .split(|unit| *unit == 0)
            .any(|name| String::from_utf16_lossy(name).contains("Yubico"))
}

/// Whether the YubiKey minidriver is registered for the YubiKey 5 cards.
fn minidriver_installed() -> bool {
    let key = wide(r"SOFTWARE\Microsoft\Cryptography\Calais\SmartCards\YubiKey Smart Card");
    let value = wide("80000001");
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        ) == 0
    }
}

/// The installers that a plugged-in YubiKey still needs.
fn missing() -> Vec<Installer> {
    if !yubikey_plugged_in() {
        return Vec::new();
    }
    let mut missing = Vec::new();
    if !piv::installed() {
        missing.push(PIV_TOOL);
    }
    if !minidriver_installed() {
        missing.push(MINIDRIVER);
    }
    missing
}

/// Whether a YubiKey is plugged in and the app cannot use it yet.
pub fn setup_needed() -> bool {
    !missing().is_empty()
}

/// The PowerShell script that downloads, checks and installs each installer.
/// msiexec exit code 3010 asks for a restart, and 1638 means that another
/// version is installed: both leave a usable install.
fn script(installers: &[Installer]) -> String {
    let mut script = String::from(
        "$ErrorActionPreference = 'Stop'\n\
         $folder = New-Item -ItemType Directory (Join-Path $env:TEMP ('opendefence-' + [guid]::NewGuid()))\n\
         try {\n",
    );
    for installer in installers {
        script.push_str(&format!(
            "  $file = Join-Path $folder '{name}'\n\
             \x20 Invoke-WebRequest -UseBasicParsing '{url}' -OutFile $file\n\
             \x20 if ((Get-FileHash $file -Algorithm SHA256).Hash -ne '{sha256}') {{ exit 2 }}\n\
             \x20 $install = Start-Process msiexec -ArgumentList '/i', ('\"' + $file + '\"'), '/qn', '/norestart' -Wait -PassThru\n\
             \x20 if ($install.ExitCode -notin 0, 1638, 3010) {{ exit 3 }}\n",
            name = installer.url.rsplit('/').next().unwrap_or("installer.msi"),
            url = installer.url,
            sha256 = installer.sha256,
        ));
    }
    script.push_str("} finally { Remove-Item -Recurse -Force $folder }\nexit 0\n");
    script
}

/// Install what a plugged-in YubiKey still needs, with one UAC prompt. Wait
/// until the installers finish. The user must plug the YubiKey in again, so
/// that Windows uses the minidriver.
pub fn install() -> Result<(), EnrollmentError> {
    let installers = missing();
    if installers.is_empty() {
        return Ok(());
    }
    run_elevated(&installers)
}

fn run_elevated(installers: &[Installer]) -> Result<(), EnrollmentError> {
    let utf16: Vec<u8> = script(installers)
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let parameters = wide(&format!(
        "-NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand {}",
        STANDARD.encode(utf16)
    ));
    let (verb, file) = (wide("runas"), wide("powershell.exe"));
    let mut info: SHELLEXECUTEINFOW = unsafe { mem::zeroed() };
    info.cbSize = mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = parameters.as_ptr();
    info.nShow = SW_HIDE;
    // The call fails when the user refuses the UAC prompt.
    if unsafe { ShellExecuteExW(&mut info) } == 0 || info.hProcess.is_null() {
        return Err(EnrollmentError::HardwareUnavailable);
    }
    let mut code = 1;
    let finished = unsafe {
        WaitForSingleObject(info.hProcess, INFINITE) == WAIT_OBJECT_0
            && GetExitCodeProcess(info.hProcess, &mut code) != 0
    };
    unsafe { CloseHandle(info.hProcess) };
    if finished && code == 0 {
        Ok(())
    } else {
        Err(EnrollmentError::HardwareUnavailable)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_script_checks_each_hash_before_it_installs() {
        let script = super::script(&[super::PIV_TOOL, super::MINIDRIVER]);
        for installer in [super::PIV_TOOL, super::MINIDRIVER] {
            let download = script.find(installer.url).expect("download");
            let check = script.find(installer.sha256).expect("check");
            let install = script[check..].find("msiexec").expect("install") + check;
            assert!(download < check && check < install);
        }
        assert!(script.contains("yubico-piv-tool-2.7.3-win64.msi"));
    }

    /// This test shows a UAC prompt and installs the minidriver again.
    #[test]
    #[ignore]
    fn the_elevated_script_installs_the_minidriver() {
        super::run_elevated(&[super::MINIDRIVER]).expect("install");
        assert!(super::minidriver_installed());
        // Needs the YubiKey plugged in and the PIV Tool installed.
        assert!(super::yubikey_plugged_in() && !super::setup_needed());
    }
}
