# Desktop app

This folder contains the Tauri shell of the OpenDefence desktop app. The app
supports Windows 11 and macOS 14 or later.

The shell loads the web UI bundle in one window. The web UI owns the
enrollment sequence, as in the Android and iOS apps. The plugins of
`@opendefence/native` are in `../native/desktop`.

## How the app works

This section and the next two sections describe the app on Windows. The
section "macOS" gives the differences on a Mac.

- The start script sets the Capacitor platform to `desktop`. The web UI runs
  in app mode, and the plugins load `native/src/desktop.ts`.
- The start script sends cross-origin HTTPS requests through the app. The
  deployment API sends no CORS headers.
- The app makes the private key in the TPM with the Microsoft Platform
  Crypto Provider. It tries RSA-4096, then P-384, then RSA-2048. A new TPM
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
  "secureEnclave". A Mac without a Secure Enclave gets no key, and the
  enrollment fails.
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
