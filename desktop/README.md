# Desktop app

This folder contains the Tauri shell of the OpenDefence desktop app. The app
supports Windows 11, macOS 14 or later, and Linux with WebKitGTK 4.1.

The shell loads the web UI bundle in one window. The web UI owns the
enrollment sequence, as in the Android and iOS apps. The plugins of
`@opendefence/native` are in `../native/desktop`.

## How the app works

This section and the next two sections describe the app on Windows. The
sections "macOS" and "Linux" give the differences on those systems.

- The start script sets the Capacitor platform to `desktop`. The web UI runs
  in app mode, and the plugins load `native/src/desktop.ts`.
- The start script sends cross-origin HTTPS requests through the app. The
  deployment API sends no CORS headers.
- The app makes the private key in the TPM with the Microsoft Platform
  Crypto Provider. It tries P-384, then RSA-4096, then RSA-2048. A new TPM
  key must sign a SHA-384 test message, because some TPMs make keys that they
  cannot use. The app reports a TPM key as "tee".
- Without a usable TPM, the app makes the key in the Microsoft Software Key
  Storage Provider. The key cannot be exported.
- The app adds the client certificate to `CurrentUser\My` and the issuing CA
  to `CurrentUser\CA`. The app adds no root certificate.
- The app keeps its state in files that DPAPI protects.
- The plugin commands answer the main window only.
- The title bars have the deployment colour. The main window has the colour
  of the selected deployment. With no selected deployment, it has the colours
  of the Windows theme. The title text is black or white, for contrast.
- The app runs the state commands one at a time. The identity core rejects a
  second call that comes while a call runs.

## Security keys on Windows

A YubiKey with PIV can keep the key, as on Linux. The app uses the retired
slots 82 to 95 only.

- The YubiKey needs the Yubico PIV Tool and the YubiKey Smart Card
  Minidriver. When a YubiKey is plugged in and one of them is missing, the
  app offers to install them. It downloads the installers from Yubico and
  checks the SHA-256 that the app pins for each one. Windows asks for
  administrator rights one time. Then remove the YubiKey and put it in again.
- An administrator can install the same software with these commands:

  ```powershell
  winget install --id Yubico.PIVTool --exact
  winget install --id Yubico.YubiKeySmartCardMinidriver --exact
  ```

- The app makes the key and signs the CSR through ykcs11 in the Yubico PIV
  Tool folder. The app asks for the PIN in a dialog of its own.
- WebView2 signs the TLS handshake through the Microsoft Smart Card Key
  Storage Provider and the YubiKey minidriver. Windows asks for the PIN in its
  own dialog.
- The app links the certificate in `CurrentUser\My` to the smart card
  container that has the public key of the slot.
- Windows keeps what it read from a card until the CHUID of the card changes.
  The minidriver shows no key on a card without a CHUID. After the app writes
  or clears a slot, it writes a CHUID with a new random card ID through
  libykpiv.
- "Use on this device" adopts a slot that another computer enrolled, as on
  Linux.
- Yubico Authenticator holds the card while it is open. Close it before you
  use the security key in the app.

## Sign-in links

- At each start, the app registers the `odenroll:` link scheme for the
  current user. It writes the keys under `HKCU\Software\Classes\odenroll` and
  registers the app in `RegisteredApplications`.
- Only one copy of the app runs. A second start sends its link to the running
  app and stops.
- The app keeps each link until the web UI listens for `signInLink` events.
  The web UI then asks the user to confirm the deployment and the callsign.

## Deployment window

`DeploymentBrowser` opens deployment pages in a second window. The main window
is hidden while the deployment window is open.

- The window gives the deployment certificate to the deployment host and its
  subdomains. Other hosts get no certificate. The user sees no certificate
  picker.
- Each deployment keeps its website data in its own folder.
- The window has no bridge to the plugins.
- With a probe, the window loads the probe page first. It shows the
  deployment only when the probe reply has the expected values.
- Links outside the deployment open in the default browser or app.
- A deployment link that opens a new window, such as a `target="_blank"`
  link, opens in a new window with the same certificate and website data.
  The "← Deployments" item closes these windows too.
- The window menu has one item, "← Deployments", with the label that the web
  UI gives. The item and the window close button both show the main window
  again and send a "closed" event with the reason "deployments".

## macOS

The app has the same windows and the same sequence on a Mac. These items are
different:

- The app makes the private key in the Secure Enclave. The key is a P-384
  key, because the Secure Enclave makes no RSA key. The app reports the key as
  "secureEnclave". A Mac without a Secure Enclave and without a security key
  gets no key, and the enrollment fails.
- The app adds nothing to a keychain. The Secure Enclave gives each key as a
  blob that only this Mac can use. The app keeps the blob and the certificate
  in its state, and it gives the certificate to the deployment window itself.
  Thus Safari and other browsers do not get the certificate. They use the
  sign-in links.
- A second key in the Secure Enclave encrypts the state files. Only this Mac
  can read the files.
- The app keeps its data in
  `~/Library/Application Support/fi.opendefence.enroll.rmapi`. WebKit keeps
  the website data of each deployment in a data store of its own.
- The `Info.plist` of the app bundle registers the `odenroll:` link scheme.
  Thus sign-in links work only with the app bundle, not with `pnpm
desktop:dev`. macOS sends each link to the running app.
- The item "← Deployments" is in a menu of its own in the menu bar. Its
  shortcut is Shift-Command-D. The close button of the deployment window also
  shows the main window again.
- The deployment windows tell the server that they are Safari. The
  deployment web UI accepts only the browsers that it knows.
- The title bars have the deployment colour, as on Windows.

Limits on macOS:

- The key blob uses an attribute name that Apple does not document. A signed
  app with a provisioning profile can keep the keys in the data protection
  keychain. The app has no such profile yet.
- The app is not signed for distribution and not notarized.

## Security keys on macOS

A YubiKey with PIV can keep the key, as on Linux. The app uses the retired
slots 82 to 95 only. The key order is the same as on Linux and Windows: P-384,
then RSA-4096, then RSA-2048. The app does not use P-256 keys.

- The YubiKey needs ykcs11 from the Yubico PIV Tool. Install it with this
  command:

  ```sh
  brew install yubico-piv-tool
  ```

- The app looks for `libykcs11.dylib` in `/opt/homebrew/lib` and in
  `/usr/local/lib`.
- The app makes the key, signs the CSR and signs each TLS handshake through
  ykcs11. The app asks for the PIN in a dialog of its own. It asks before it
  opens the deployment window, and it keeps the PIN only while the card
  session is open.
- The smart card driver of macOS cannot sign with the retired slots. It
  offers them for key management only. Thus the app adds nothing to a
  keychain, and Safari and other browsers do not get the key. They use the
  sign-in links.
- The app gives WKWebView a key object of its own, which sends each signature
  request to the YubiKey. The Security framework does the hashing and the
  padding.
- "Use on this device" adopts a slot that another computer enrolled, as on
  Linux. Removing such a deployment leaves the key on the security key.
- When the user removes the security key, the app closes the deployment
  windows.

Limits of security keys on macOS:

- The key object uses `SecKeyCreate`, which is in a private header of the
  Security framework. The unit tests of `mac/cardkey.rs` fail when a new macOS
  changes it. A signed app with a provisioning profile can use a
  CryptoTokenKit extension instead.
- Homebrew libraries belong to the user, not to the system. A signed app must
  bundle ykcs11.
- The app bundle has the hardened runtime. `Entitlements.plist` turns off
  library validation, because macOS otherwise refuses a library that Apple or
  the team of the app did not sign. Remove the entitlement when the app
  bundles ykcs11.

## Linux

The app has the same windows and the same sequence on Linux. These items are
different:

- The app makes the private key in the TPM through tpm2-pkcs11, in a token
  of its own. It tries P-384, then RSA-4096, then RSA-2048, and each new key
  signs a SHA-384 test message, as on Windows. The app reports a TPM key as
  "tee". The token PIN is in `state/token.pin`, which only the user can read.
- Without tpm2-pkcs11 or access to the TPM, the app makes a software P-384
  key. The identity state keeps the key. The app asks the user before it
  sends the request of a software key.
- The app finds tpm2-pkcs11 in the p11-kit module folder, such as
  `/usr/lib/x86_64-linux-gnu/pkcs11`.
- tpm2-pkcs11 1.9.1 on Ubuntu cannot make its store. When there is no store,
  the app makes an empty store file in `~/.local/share/tpm2-pkcs11`, and
  tpm2-pkcs11 fills it.
- The user needs access to `/dev/tpmrm0`. On most distributions, the user
  must be in the `tss` group.
- An AES-256-GCM key encrypts the state files. An RSA key in the TPM
  protects the AES key. Without a TPM, the desktop keyring (Secret Service)
  keeps the AES key: GNOME Keyring or KWallet. With neither, the app saves no
  state.
- The app adds the certificate to no system store. It gives the certificate
  to the deployment window itself. The WebKit network process opens the TPM
  key through its PKCS#11 URI, so p11-kit must list the tpm2-pkcs11 module.
  The Debian package `libtpm2-pkcs11-1` does this.
- The app keeps its data in `~/.local/share/fi.opendefence.enroll.rmapi`.
- At each start, the app writes a desktop entry for the `odenroll:` link
  scheme to `~/.local/share/applications` and makes it the default handler
  with `xdg-mime`. An AppImage registers the AppImage file.
- The item "← Deployments" is in the menu bar of the deployment window, as
  on Windows.
- The title bars have the deployment colour where GTK draws the title bar,
  as on Wayland. Where the window manager draws the title bar, the windows
  keep the theme colours.
- A security key slot that another computer enrolled can serve this
  computer too. In the list of keys on the security key, "Use on this device"
  asks for the deployment address. The app checks that the certificate in the
  slot leads to the root of that deployment, and that the card has the key of
  the certificate. The deployment window probe then checks that the
  deployment accepts the key. Removing such a deployment leaves the key on the
  security key.
- The list of keys on the security key shows the slot of each deployment on
  this device as in use. This includes a deployment that waits for approval
  and a deployment with an expired certificate. The app does not clear or
  reuse such a slot. For an expired deployment, the list offers to remove the
  deployment. For an expired certificate of another computer, the list does
  not offer "Use on this device".
- Before the app removes the key of a deployment, it compares the public key
  in the slot with the saved public key of the deployment. If they are not the
  same, the app keeps the key in the slot and removes only the deployment.
  This applies on Windows and macOS too.
- A slot file without a saved key, such as after an aborted enrollment, does
  not clear a slot that has a deployment certificate. Another deployment can
  use that slot now.

Limits on Linux:

- tpm2-pkcs11 1.9 can return objects that do not match a search, and the
  objects of an old key for a new one. The app checks each object again, and
  it does not use a key that it did not make.
- The app is tested in WSL with swtpm behind `tpm2-abrmd`, and on Ubuntu
  26.04 with an Infineon SLB9670 TPM. Sign-in links are not tested.
- The Infineon SLB9670 cannot make an RSA-4096 key or a P-384 key. With it,
  the app uses a TPM RSA-2048 key.

## Limits

- The tests used links from PowerShell (`Start-Process`). Links from Edge,
  Chrome and Firefox are not tested.
- The AMD firmware TPM on the test PC cannot make an RSA-4096 key and cannot
  sign a SHA-384 digest with a P-384 key. On that PC the app uses a TPM
  RSA-2048 key.

## Run the app

Install Node.js 24, pnpm 11 and Rust. Run the commands from the repository
root.

```sh
pnpm install
pnpm desktop:dev
```

## Build the app for macOS

```sh
pnpm desktop:build:mac
```

The command writes
`desktop/target/release/bundle/macos/OpenDefence.app`. Add `--debug` for a
debug build in `desktop/target/debug`.

## Build the app for Linux

Install the build packages. On Debian and Ubuntu:

```sh
sudo apt install build-essential pkg-config libwebkit2gtk-4.1-dev \
  libsoup-3.0-dev libssl-dev libdbus-1-dev librsvg2-dev file libfuse2t64
```

To run the app with `pnpm desktop:dev`, also install the packages that the
deb recommends. Without them, the app makes no TPM key and cannot use a
security key.

```sh
sudo apt install libtpm2-pkcs11-1 xdg-utils ykcs11 pcscd
```

Then build the deb package and the AppImage:

```sh
pnpm desktop:build:linux
```

The command writes the bundles to `desktop/target/release/bundle/deb` and
`desktop/target/release/bundle/appimage`. In WSL, use a clone in the Linux
file system with its own `node_modules`: the Windows install of the Tauri CLI
does not run on Linux.

To test TPM keys without a TPM, run swtpm behind a resource manager.
tpm2-pkcs11 needs one: without it, the TPM runs out of room for keys.

```sh
sudo apt install swtpm tpm2-abrmd libtpm2-pkcs11-1
mkdir -p /tmp/swtpm
swtpm socket --tpm2 --tpmstate dir=/tmp/swtpm --server type=tcp,port=2321 \
  --ctrl type=tcp,port=2322 --flags not-need-init,startup-clear --daemon
tpm2-abrmd --session --tcti=swtpm:port=2321 &
export TPM2_PKCS11_TCTI=tabrmd:bus_type=session
```

## Test door of debug builds

macOS has no WebDriver for the web views of an app. A debug build can open a
test door for scripts. Release builds do not contain the door.

Start the app with `OPENDEFENCE_E2E_PORT=<port>`. The app then listens on
`127.0.0.1:<port>`. Each line that a script sends is one JSON request, and the
app answers with one JSON line.

- `{"window": "main", "js": "document.title"}` gives the value of the
  JavaScript expression in the window. The window labels are `main`,
  `deployment` and `deployment-popup-<number>`.
- `{"window": "deployment", "close": true}` closes the window, as the close
  button does.
- `{"window": "main", "snapshot": "/tmp/main.png"}` writes a picture of the
  window with its title bar to a PNG file. This request is for macOS only.
- `{}` gives the label, the title, the address and the visibility of each
  window.

## Build the portable app

The portable app is one exe file. It needs no installer and no other files.

```sh
pnpm desktop:build
```

The command writes `desktop/target/release/opendefence-desktop.exe`.

- The exe contains the web UI. It links the C runtime and the WebView2
  loader statically. It uses only DLLs that Windows supplies.
- The exe uses the WebView2 runtime that Windows 11 supplies.
- The exe keeps its data in `%LOCALAPPDATA%\fi.opendefence.enroll.rmapi`, not
  next to the exe. The keys are in the TPM of the PC, and DPAPI protects the
  state for the Windows user. Thus the data cannot move to another PC.
- At each start, the exe registers the `odenroll:` link scheme to its current
  path. If you move the exe, start it one time from its new location.

To make an installer, run this command:

```sh
pnpm exec tauri build --config desktop/tauri.conf.json
```

The command writes
`desktop/target/release/bundle/nsis/OpenDefence_<version>_x64-setup.exe`.
The installer installs the app for the current Windows user. It does not
require administrator rights.
