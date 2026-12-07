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
- The app makes the private key in the Microsoft Software Key Storage
  Provider. The key cannot be exported.
- The app adds the client certificate to `CurrentUser\My` and the issuing CA
  to `CurrentUser\CA`. The app adds no root certificate.
- The app keeps its state in files that DPAPI protects.
- The plugin commands answer the main window only.

## Limits

- `DeploymentBrowser` rejects each call. Phase 2 adds the deployment web view
  with the client certificate.
- The app does not use the TPM. The TPM on the test PC cannot sign a SHA-384
  digest and cannot make an RSA-4096 key.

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
