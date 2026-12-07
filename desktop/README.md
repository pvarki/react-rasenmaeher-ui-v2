# Desktop app

This folder contains the Tauri shell of the OpenDefence desktop app. The app
supports Windows only.

The shell loads the web UI bundle in one window. The web UI owns the
enrollment sequence, as in the Android and iOS apps. The plugins of
`@opendefence/native` are in `../native/desktop`.

## How the app works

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
- The window menu has one item, "← Deployments", with the label that the web
  UI gives. The item and the window close button both show the main window
  again and send a "closed" event with the reason "deployments".

## Limits

- The app does not register the `odenroll:` link scheme. A sign-in link from
  another app cannot reach the desktop app yet.
- The AMD firmware TPM on the test PC cannot make an RSA-4096 key and cannot
  sign a SHA-384 digest with a P-384 key. On that PC the app uses a TPM
  RSA-2048 key.

## Run the app

Install Node.js 24, pnpm 11 and Rust. Run the commands from the repository
root.

```sh
pnpm install
pnpm exec tauri dev --config desktop/tauri.conf.json
```

To make an installer, run this command:

```sh
pnpm exec tauri build --config desktop/tauri.conf.json
```
