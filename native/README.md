# OpenDefence app

The web UI is also a Capacitor 9 app for Android and iPhone. The app enrolls
a device with a key that stays on the device. Then it shows the deployment
pages with the certificate of that key.

The plan and the reasons are in
[the idiomatic Capacitor plan](https://github.com/pvarki/native_mobile_app_test/blob/main/docs/handoff-idiomatic-capacitor.md).

## Parts

| Part                              | Contents                                                             |
| --------------------------------- | -------------------------------------------------------------------- |
| `../capacitor.config.ts`          | The app identifier `fi.opendefence.enroll.rmapi` and the web folder. |
| `../android`, `../ios`            | The shells from `npx cap add`. Keep the changes in them small.       |
| `src`                             | The TypeScript interface of the plugins.                             |
| `android`, `ios`, `Package.swift` | The Kotlin and Swift code of the plugins.                            |
| `core`                            | The Rust core: certificate rules, link parsers, deployment list.     |
| `tests/fixture`                   | A local test server with the enrollment API.                         |

This directory is one local plugin package, `@opendefence/native`. It has
three plugins:

- `DeviceIdentity`: the deployment list, the device key, the CSR, the
  certificate chain and one protected session value for each deployment.
- `DeploymentBrowser`: a second web view for the deployment pages. It has the
  certificate and the website data of one deployment. It has no bridge to the
  plugins. On Android and iPhone, a link with `target=_blank` opens a second
  window in the same browser. Tabs at the bottom switch between the windows.
  The close button of a tab closes its window. On Android, Back on the first
  page of a window also closes the window.
- `PrivacyCover`: keeps the app content out of the app switcher preview.

Keep this package free of imports from the web UI source. A second app will
use the same package.

## The three modes of the web UI

| Mode         | Where the web UI runs                                | What differs                                                 |
| ------------ | ---------------------------------------------------- | ------------------------------------------------------------ |
| Browser mode | A browser. The deployment serves the web UI.         | Nothing.                                                     |
| App mode     | The bundle in the app.                               | The enrollment routes only. The API address is a deployment. |
| Remote mode  | The deployment browser. The deployment serves pages. | Nothing. The server sees the certificate.                    |

`src/lib/native.ts` of the web UI has the mode check. Do not read the user
agent or `window.Capacitor` in other files.

## Links that open the app

A deployment gives these links to a browser that has no certificate:

- `odenroll://auth?url=` comes from `public/od-handoff.html`. The app completes
  a sign-in.
- `odenroll://open?url=` comes from `public/od-open.html`. The edge returns
  this page in place of the 403 of a page load on an mTLS host, for example a
  CryptPad link from Matrix. The app opens the page with its fragment.
- `odenroll://join?url=` comes from the login page of an invite link. The app
  opens the invite and makes its own key. The mTLS error page gives
  `odenroll://open` with the `mtls.` address of the deployment.

The web UI uses one string for these buttons: `common.continueInApp`. The two
static pages have the same English text.

The user confirms the deployment and the callsign before the app uses the
certificate. On Android, `od-open.html` uses an `intent:` link that names the
app package, so no other app gets the link. Without the app, Android opens the
deployment front page.

## Rules of the plugin interface

1. No method signs data from the caller.
2. No method returns a private key or a key handle.
3. The plugin reads the deployment domain from its own saved list.
4. Each method that starts a long operation takes the deployment `id`.
5. In a browser, Capacitor rejects each call.

## Device keys

The core sets the key order in `KEY_PREFERENCE` (`core/src/certificate.rs`).
All platforms use the same order and the same check. A hardware key comes
before a software key. The app does not use P-256 keys.

On an iPhone:

- The app asks the Secure Enclave for a P-384 key.
- Apple documents P-256 as the only key type of the Secure Enclave. But an
  iPhone 12 with iOS 27.2.1 makes and uses a P-384 key in the Secure Enclave
  (tested on 2026-12-09). Other models and iOS versions are not tested.
- If the request fails, the app makes a software key in the keychain. The key
  is `WhenUnlockedThisDeviceOnly`, and no API exports it. The simulator has no
  Secure Enclave, so it always gets a software key.
- `keySecurity` tells where the key is on the device.

iOS keeps keychain items after the user removes the app. When the app starts
after a new install, it removes the deployments, the keys and the sessions of
the earlier install.

Keep the Secure Enclave code. The Secure Enclave supports post-quantum
signature keys from iOS 26. When TLS also supports them, the app can use them
with the same check.

On an iPhone or iPad with a YubiKey:

- Turn on **Use a YubiKey** on the Join or Deployments screen.
  The setting is off by default. Connect the key after you turn it on.
  iOS can ask for token access again. Turn the setting off to stop card
  access. This keeps the deployments and the keys on the card.
- The YubiKey must be in the USB-C port. iOS 16 and later read a smart card
  there. The app does not use NFC or the Lightning port.
- The app works as on Android (see below): the same slots, firmware, PIN
  dialog, certificate in the slot and closing on removal.
- The app signs the certificate request with YubiKit. The app writes the
  issued certificate to the slot that holds the matching key.
- The CryptoTokenKit extension reads the retired slots when you connect
  the key. After enrollment, disconnect the key. Connect it again before
  you open the deployment. The extension does not need the Key History object.
- The app uses the `com.apple.token` keychain group to find the key.
  The extension publishes key references for P-384, RSA-2048 and RSA-4096.
  Use uncompressed PIV certificates and the PIN policy `Once`.
- Enter the PIN on the number pad in the app. The extension never sends
  a PIN. It signs only with the card, slot and certificate that the app
  selected for a client certificate challenge.
- The app and extension share a keychain group for this permission.
  The permission expires after 15 seconds. The app removes it when the
  browser closes. Other apps with token access can request a signature
  with the same key during this interval. Disconnect the key after use.
- Use a physical device for USB tests. The simulator cannot see a security
  key on the Mac.

On Android with a YubiKey:

- Plug the YubiKey into the USB port. Android asks once for access to the
  key. Allow it.
- If a YubiKey is plugged in at the first key request, the app makes the key
  on the YubiKey. Nothing weaker counts. Without a YubiKey, the app uses
  StrongBox or the TEE.
- The app uses PIV (the smart card application of the YubiKey). It makes
  each key in a free retired slot, 82 to 95. It does not touch slots 9a, 9c,
  9d and 9e, or a slot that has a key or a certificate.
- The YubiKey needs firmware 5.3 or later. RSA-4096 needs firmware 5.7.
- Key generation needs the default management key, or a management key that
  the YubiKey keeps behind the PIN.
- The app asks for the PIN in its own dialog, with its own number keys. The
  PIN must have digits only.
- After approval, the app writes the certificate into the slot. The slot list
  shows the callsign and the issuer of each slot.
- When the user removes the YubiKey, the deployment browser closes.

### The YubiKey is also a keyboard

A YubiKey has an OTP interface. The OTP interface is a USB keyboard. When the
YubiKey is plugged in, Android, iOS and iPadOS see a physical keyboard. Then
they do not show the on-screen keyboard. The user cannot type in a text
field. For example, the user cannot enter an invite, a callsign or the
address of a deployment to adopt a slot.

The PIN dialog of the app has its own number keys. It does not need the
on-screen keyboard.

Do one of these steps to type with the YubiKey plugged in:

- In Android settings, turn on "Show on-screen keyboard" for physical
  keyboards. The path is usually Settings > System > Keyboard > Physical
  keyboard. The name of the menu can be different on some phones.
- On an iPad, touch and hold the keyboard button in the shortcut bar at the
  bottom of the screen. The on-screen keyboard opens.
- On an iPhone, iOS has no setting for this. Use the next step.
- Turn off the OTP interface of the YubiKey on a computer. Then plug the
  YubiKey in again. This also stops the one-time passwords of the YubiKey.

  ```sh
  ykman config usb --disable OTP
  ```

As an alternative, type the text before you plug in the YubiKey. Then plug
it in when the app needs the key.

## Build

Install [Rustup](https://rustup.rs/), Node.js 24 and pnpm 11. The Rust
toolchain file selects Rust 1.98.1. Run the commands from the repository
root.

```sh
pnpm install
pnpm run build
```

Run `pnpm run build` and `npx cap sync` again after each change in the web
UI.

### Android

Install Android SDK Platform 37.0, Build Tools 36.0.0 and NDK
28.2.13676358. Set `ANDROID_HOME`. Set `JAVA_HOME` to a JDK that supports
Gradle 9. The app needs Android 12 or later, and a current Android System
WebView.

```sh
rustup target add aarch64-linux-android x86_64-linux-android
npx cap sync android
android/gradlew -p android :app:assembleDebug
```

The Gradle build runs `native/scripts/generate-bindings.sh android`. The
script builds the Rust core and makes the Kotlin bindings.

### iPhone

Use Xcode 27.2. The app needs iOS 17 or later.

```sh
export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
rustup target add aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios
native/scripts/generate-bindings.sh apple
npx cap sync ios
open ios/App/App.xcodeproj
```

Run the bindings script again after a change in the Rust core. Xcode cannot
resolve the package before the script makes the Rust library.

### iOS versions

Use the version commands in the repository README.
For example, `2.9.2+261210` sets the iOS version to `2.9.2` and the build
number to `261210`. TestFlight CI adds the workflow run number and attempt
to the build number. For example, the first build is `261210.1.1`.

## Checks

```sh
pnpm exec vitest run
(cd native && cargo test --locked --workspace)
pnpm exec prek run --all-files
android/gradlew -p android :opendefence-native:lintDebug
android/gradlew -p android :opendefence-native:testDebugUnitTest
xcodebuild test -project ios/App/App.xcodeproj -scheme App -only-testing:AppTests \
  -destination 'platform=iOS Simulator,name=<simulator>'
```

## Local test server

The test server has the enrollment API and an mTLS host. It needs Podman.

```sh
native/tests/fixture/start.sh
```

The server listens on host loopback port 18443. Its host names resolve to
loopback. The script copies the public root to
`native/.cache/fixture/root.pem`.

- Android: build the debug app after the script. The debug app then trusts
  the root. Run `adb reverse tcp:18443 tcp:18443`.
- iPhone Simulator: add the root to the simulator.

  ```sh
  openssl x509 -in native/.cache/fixture/root.pem -outform DER -out /tmp/root.cer
  xcrun simctl keychain booted add-root-cert /tmp/root.cer
  ```

In the app, enter `https://join.127.0.0.1.sslip.io:18443/login?code=FIXTURE`
and a callsign. The server approves the request after some seconds. A second
deployment is at `https://join2.127.0.0.1.sslip.io:18443`.

Stop the server after the test.

```sh
podman stop opendefence-enrollment-fixture
```

## UI tests for iPhone

The target `AppUITests` taps and types in the app on a simulator. It needs
the local test server and a simulator that trusts its root. See "Local test
server".

```sh
xcrun simctl create od-uitest "iPhone 17"
xcodebuild test -project ios/App/App.xcodeproj -scheme App \
  -destination 'id=<simulator id>'
```

Each test removes all deployments through the app before it starts and
after it ends. A test enrolls with a new callsign, because the test server
accepts each callsign once. Two tests enroll two callsigns on one deployment.

To use another deployment, set these variables before `xcodebuild`.
Xcode passes `TEST_RUNNER_<NAME>` to the tests as `<NAME>`.

| Variable                     | Default                                      |
| ---------------------------- | -------------------------------------------- |
| `TEST_RUNNER_DEPLOYMENT_URL` | `https://join.127.0.0.1.sslip.io:18443`      |
| `TEST_RUNNER_INVITE_CODE`    | `FIXTURE`                                    |
| `TEST_RUNNER_MTLS_URL`       | `https://mtls.join.127.0.0.1.sslip.io:18443` |

The tests remove all deployments of the app on the device. Do not run them
on a device that has real enrollments.

To run on an iPhone, sign the test runner with your team and unlock the
phone. Turn on "Enable UI Automation" in Settings > Developer.

```sh
xcodebuild test -project ios/App/App.xcodeproj -scheme App \
  -destination 'id=<device id>' DEVELOPMENT_TEAM=<team id> \
  -allowProvisioningUpdates
```

A real deployment needs an administrator to approve each new callsign. The
tests print the line `E2E-APPROVAL <callsign> <code>` to the `xcodebuild`
output. Save the output with `tee <log file>`. A script can read the lines
from the file and approve each callsign with the REST administrator
certificate of the deployment.
