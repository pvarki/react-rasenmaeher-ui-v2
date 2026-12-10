# Handoff: Require hardware-protected client keys in rmapi

For the agent or developer who changes the rasenmaeher API server (rmapi,
Python/FastAPI) so that a deployment can require hardware-protected client
keys. Written from the OpenDefence enrollment app (branch
`modular-ui/desktop-linux-yubikey`). Claims were checked against the sources
at the end in December 2026. A [n] after a claim points to a source.
"Not confirmed" means we found no primary source.

## Goal

An admin sets a minimum key protection level per deployment. rmapi issues a
client certificate only if the device proves that its key meets that level.
Admin approval of the invite still gates issuance.

## Today: what the CSR proves

- The app makes a device key and sends a PKCS#10 CSR to
  `POST /api/v1/enrollment/invitecode/enroll`. An admin approves. The app
  gets the certificate and uses it for mTLS. The frontend proxy checks OCSP.
- Key storage: Android StrongBox or TEE, macOS Secure Enclave
  (app-owned key, P-384), iOS Secure Enclave P-384 or a software key (see
  `native/README.md`, "Device keys"), Windows TPM through CNG, Linux TPM through
  tpm2-pkcs11 or YubiKey PIV retired slots 82 to 95 through ykcs11.
  Key order: P-384, then RSA-4096, then RSA-2048.
- The CSR proves only that the sender holds the private key. It says nothing
  about where the key lives. The app's `keySecurity` value is a client claim
  that rmapi never sees (`native/core/src/certificate.rs`, `create_csr`).
- In "kubev1", certificates live as long as the deployment. So issuance is
  the only point where rmapi checks the key.

## Proposal

**Use ACME `device-attest-01`.** Do not invent our own evidence protocol.
rmapi already has an ACME signer for iPhone configuration profiles.

- The draft is `draft-ietf-acme-device-attest-10` (August 2026). It is in the
  RFC Editor queue, not yet an RFC [1].
- The client answers the challenge with `attObj`, a WebAuthn attestation
  object [1]. The draft defines no formats of its own. It uses the WebAuthn
  format registry and leaves verification to each format [1].
- The attestation signs the ACME key authorization (token plus account key).
  Formats that an outside authority signs (such as Apple's) sign only the
  token [1].
- The server must check that the attested public key equals the CSR public
  key [1]. step-ca does this at finalize [11].
- The identifier type is `permanent-identifier` (a device serial) [1].

**Invite code as External Account Binding (EAB).** RFC 8555 §7.3.4 lets the
server require an EAB when the client creates an ACME account [2]. Make each
invite code an EAB key ID plus HMAC key. Admin approval: keep the order in
`processing` at finalize until an admin approves, with `Retry-After` [2].
Exception: Apple's MDM ACME payload has no EAB field. It sends a
`ClientIdentifier` as the `permanent-identifier` instead [3]. Use the
`ClientIdentifier` as the one-time invite code on that path.

**Normalized result.** Each format verifier returns:

```json
{
  "protection": "software|tee|dedicated|smartcard",
  "vendor": "apple|google|yubico|infineon|...",
  "format": "apple|apple-appattest|android-key|step|tpm",
  "details": {
    "serial": "...",
    "firmware": "...",
    "pinPolicy": "...",
    "touchPolicy": "..."
  }
}
```

Store it with the issued certificate. Compare `protection` with the
deployment minimum:

| Level | Name                   | Accepts `protection`            |
| ----- | ---------------------- | ------------------------------- |
| 1     | Non-software key       | `tee`, `dedicated`, `smartcard` |
| 2     | Dedicated hardware key | `dedicated`, `smartcard`        |
| 3     | Smartcards only        | `smartcard`                     |

## Evidence per platform and level

| Platform                                    | Evidence (format)                                                             | Gives                                                                                  | Caveats                                                                                                                  |
| ------------------------------------------- | ----------------------------------------------------------------------------- | -------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------ |
| Android                                     | Key attestation (`android-key`)                                               | `tee` if `attestationSecurityLevel` = TrustedEnvironment, `dedicated` if StrongBox [4] | Leaked factory keys: check the revocation list [4]. Software attestation uses a public key: reject non-Google roots [4]. |
| iPhone, unmanaged                           | App Attest (`apple-appattest`, our own binding)                               | `tee` (level 1)                                                                        | Proves our genuine app on a genuine device, not where the TLS key lives. See iPhone section.                             |
| iPhone/iPad, MDM                            | Managed Device Attestation (`apple`)                                          | `dedicated`                                                                            | Needs MDM. Our app gets the key only on iOS 18.4+ [7].                                                                   |
| macOS                                       | MDA (`apple`), macOS 14+ on Apple silicon [3][5]; App Attest on macOS 27+ [6] | `dedicated` (MDA) or `tee` (App Attest)                                                | Before macOS 27, App Attest `isSupported` is false on a Mac [8].                                                         |
| Windows                                     | TPM (`tpm`)                                                                   | `dedicated` for a discrete TPM, `tee` for a firmware TPM                               | Needs an AK certificate chain. See TPM section.                                                                          |
| Linux                                       | TPM (`tpm`)                                                                   | as Windows                                                                             | tpm2-pkcs11 has no certify call. The client needs tpm2-tss.                                                              |
| YubiKey (all desktops, iPhone with YubiKit) | PIV attestation (`step`)                                                      | `smartcard`                                                                            | Yubico only. No nonce in the certificate. See YubiKey section.                                                           |
| Other PIV cards                             | none                                                                          | software-equal                                                                         | NIST PIV defines no key attestation (not confirmed). Nitrokey 3 has no documented PIV attestation [16].                  |

## iPhone

**Unmanaged phones: App Attest only, level 1.**

- `DCAppAttestService` makes its own key in the Secure Enclave [9]. It can't
  attest another key, so it does not prove where our TLS key lives.
- Format `apple-appattest`. `x5c` chains to the Apple App Attestation Root
  CA [10].
- Nonce check: `nonce = SHA256(authData || clientDataHash)`, compared with
  the octet string in extension `1.2.840.113635.100.8.2` [10].
- `rpIdHash` = SHA256 of the App ID (`TeamID.bundleID`; on macOS the signing
  identifier). `counter` must be 0. `aaguid` is `appattestdevelop` or
  `appattest` plus seven `0x00` bytes. `credentialId` is the SHA256 of the
  public key [10].
- Newer checks: the `apple_validation_category_01` and
  `apple_bundle_version_01` extensions. On macOS the `aclBlob` extension
  `1.2.840.113635.100.8.6` must equal a fixed value (SIP and full security
  mode) [10].
- Our binding (not a standard, we define it): `clientData` = key
  authorization + `.` + base64url(SHA256(DER SPKI of the TLS key)). At
  finalize, rmapi checks that the CSR SPKI matches.
- Weakness: Apple says an attacker who modifies the OS might get past App
  Attest. A single compromised device can serve many attestations. The
  receipt gives a fraud metric, an approximate count of attestations per
  device [12]. A jailbroken phone with hooks could attest a genuine app while
  making the TLS key in software.
- The Secure Enclave is dedicated hardware. We still class this as level 1
  because the proof is indirect. Product owner: confirm.

**YubiKey with YubiKit: level 2 or 3 without MDM.**

- YubiKit iOS (`attestKeyInSlot`) and the newer Yubico Swift SDK
  (`PIVSession.attestKey(in:)`) both send the PIV attest command [13][14].
  The Swift SDK connects over NFC, Lightning and USB-C [14].
- USB-C on iOS 16+ needs the `com.apple.security.smartcard` entitlement and
  supports only the smart card applets [13].
- Caveat: the TLS key must sign at each mTLS handshake. Over NFC this means a
  tap per handshake. Test whether that is usable in the web view
  (not confirmed).

**MDM phones: Managed Device Attestation, level 2.**

- MDA needs iOS 16, iPadOS 16.1, macOS 14 or tvOS 16 or later, and an A11
  Bionic or later (Apple silicon on Mac) [5].
- ACME payload `com.apple.security.acme` with `HardwareBound` = true and
  `Attest` = true. The OS makes the key in the Secure Enclave, P-256 or
  P-384 [3]. The payload does not require supervision and is allowed in
  User Enrollment [3].
- The OS is the ACME client, not our app. The challenge is
  `device-attest-01`, format `apple` [3].
- The leaf chains to the Apple Enterprise Attestation Root CA. OIDs: serial
  `1.2.840.113635.100.8.9.1`, UDID `.9.2`, sepOS version `.10.2`, freshness
  code `.11.1`; later OS version `.10.1`, LLB version `.10.3`; macOS SIP
  `.13.1`, secure boot `.13.2`. Serial and UDID are omitted in User
  Enrollment [15].
- Freshness code = SHA256 of the ACME challenge `token` [3].
- **Can our app use that identity? Yes, on iOS/iPadOS 18.4+ (macOS 27+).**
  The ManagedApp framework gives an app the identities that the MDM
  provisions for it, including ACME identities with hardware-bound keys and
  attestation [7][17]. The app reads a `SecIdentity` from
  `ManagedAppIdentitiesProvider` and can use it for client TLS [17]. The MDM
  must use declarative management: configuration
  `com.apple.configuration.app.managed` (iOS 17.2+) with an
  `com.apple.asset.credential.acme` asset [18][19]. Apple says it works with
  all MDM enrollment types [17].
- Before iOS 18.4, a profile-installed identity is usable by Apple apps and
  system services, not by our app (not confirmed).

## Server checks per format

Every format: verify the chain to a pinned root, check freshness, check that
the attested key equals the CSR key, then map to the normalized result.

- **`apple` (MDA):** root Apple Enterprise Attestation Root CA [15].
  Freshness OID `.11.1` = SHA256(token) [3]. Leaf public key = CSR key [11].
  `ClientIdentifier` = invite code.
- **`apple-appattest`:** root Apple App Attestation Root CA. Run every step
  in [10]. Recompute our `clientData` binding. Store the receipt and keep
  the key ID unique [10][12].
- **`android-key`:** roots from `https://android.googleapis.com/attestation/root`.
  A new EC P-384 root signs chains from 1 February 2026, so trust old and new
  roots [4]. Check every chain certificate against
  `https://android.googleapis.com/attestation/status` [4]. Read the first
  `1.3.6.1.4.1.11129.2.1.17` extension from the root side, not the leaf [4].
  `attestationChallenge` = key authorization [11]. Map `attestationSecurityLevel`
  [4]. Optional: require a verified boot state and a locked bootloader.
  Factory keys expire, but stay valid unless revoked. Remote Key
  Provisioning certificates must pass the validity check [4]. Google
  recommends its Kotlin verifier library [4].
- **`step` (YubiKey PIV):** chain is slot attestation cert, then the f9
  certificate, then a Yubico root. Roots: Yubico PIV Root CA Serial 263751,
  and Yubico Attestation Root 1 for firmware 5.7.4+ [20]. The attestation
  certificate has no nonce [20]. Freshness: the attested key signs the key
  authorization (`sig`) [11]. Extensions under `1.3.6.1.4.1.41482.3`:
  `.3` firmware, `.7` serial, `.8` PIN and touch policy, `.9` form factor
  (0x80 bit = FIPS), `.10` FIPS and `.11` CSPN (on the f9 certificate
  only) [20]. Only keys generated on the card get an attestation [20].
- **`tpm`:** WebAuthn TPM format: AK certificate, `certInfo`, `pubArea`,
  `sig`. step-ca has no default root. It needs an AK certificate with an
  empty subject and EKU `2.23.133.8.3` [11]. So rmapi (or a separate
  attestation CA) must first certify the AK: check the EK certificate
  against the maker's CA, then do credential activation (not confirmed which
  library; go-attestation does this, Windows support immature [21]).
  Discrete or firmware: take the maker from the EK certificate chain, not
  from what the client reports. TCG vendor IDs: `IFX`, `STM `, `NTC ` are
  chip makers; `AMD `, `INTC` are firmware TPMs; `MSFT` and `QCOM` need a
  decision [22].

Revocation: rmapi checks at issuance only. kubev1 certificates live long, so
re-check the Android status list on a schedule and revoke through OCSP when an
attestation key is revoked.

Reference code: step-ca implements `apple`, `step`, `tpm` [23], and
`android-key` on the main branch since July 2026 [11]. The newest tagged
release we found is v0.30.2 (March 2026), before that change.

## Client work in this repo

- **Core ACME client** in `native/core`: account with EAB, new order with
  `permanent-identifier`, fetch the challenge, build `attObj`, finalize with
  the CSR from `create_csr`, poll while `processing`.
- **Android:** call `setAttestationChallenge(keyAuthorization)` when making
  the key. Send the chain as `android-key`.
- **iOS, unmanaged:** App Attest key plus our `clientData` binding.
- **iOS, MDM:** read the identity with `ManagedAppIdentitiesProvider` and
  skip our own enrollment.
- **YubiKey, desktop:** ykcs11 shows each attestation certificate as an
  object with the key's `CKA_ID`, made on read [24]. Also read the f9
  certificate (`native/desktop/src/linux/piv.rs`). Sign the key
  authorization with the slot key.
- **YubiKey, iPhone:** add YubiKit or the Swift SDK.
- **TPM, Windows and Linux:** make an AK, get it certified, then
  `TPM2_Certify` the TLS key. On Windows the documented `NCryptCreateClaim`
  types are VBS only [25]. Use TBS and raw TPM commands (not confirmed).
  AD CS TPM attestation supports only RSA keys [26]; TPM2 itself has no such
  limit.

## Open questions

- Is App Attest on an unmanaged iPhone level 1, or level 2 because the
  Secure Enclave is dedicated hardware?
- Is a discrete TPM level 2? Does Microsoft Pluton count?
- Level 3: should it reject always-plugged forms (YubiKey Nano, form factor
  `02`/`04`) or require a PIN policy other than "never"?
- Should the certificate carry the level, for example as a policy OID, so
  the proxy can check it per service?
- On the MDM path, who creates the `ClientIdentifier`: rmapi, or the MDM
  admin?

## Sources

1. https://datatracker.ietf.org/doc/draft-ietf-acme-device-attest/
2. https://www.rfc-editor.org/rfc/rfc8555 (§7.1.6, §7.3.4)
3. https://developer.apple.com/documentation/devicemanagement/acmecertificate
4. https://developer.android.com/privacy-and-security/security-key-attestation
5. https://support.apple.com/guide/deployment/managed-device-attestation-dep28afbde6a/web
6. https://developer.apple.com/videos/play/wwdc2026/201/
7. https://developer.apple.com/documentation/managedapp
8. https://developer.apple.com/documentation/devicecheck/dcappattestservice/issupported
9. https://developer.apple.com/documentation/devicecheck/establishing-your-app-s-integrity
10. https://developer.apple.com/documentation/devicecheck/validating-apps-that-connect-to-your-server
11. https://github.com/smallstep/certificates/blob/master/acme/challenge.go and `acme/order.go`
12. https://developer.apple.com/documentation/devicecheck/assessing-fraud-risk
13. https://github.com/Yubico/yubikit-ios (README, `YKFPIVSession.h`)
14. https://github.com/Yubico/yubikit-swift (README, `PIVSession.swift`)
15. https://developer.apple.com/documentation/devicemanagement/deviceinformationresponse/queryresponses-data.dictionary (`DevicePropertiesAttestation`)
16. https://docs.nitrokey.com/nitrokey3/faq
17. https://developer.apple.com/videos/play/wwdc2025/203/
18. https://developer.apple.com/documentation/devicemanagement/appmanaged
19. https://developer.apple.com/documentation/devicemanagement/assetcredentialacme
20. https://developers.yubico.com/PIV/Introduction/PIV_attestation.html
21. https://github.com/google/go-attestation
22. https://trustedcomputinggroup.org/wp-content/uploads/TCG-TPM-Vendor-ID-Registry-V1.08-pub.pdf
23. https://smallstep.com/docs/step-ca/provisioners/#acme-attestation-formats
24. https://developers.yubico.com/yubico-piv-tool/YKCS11/
25. https://learn.microsoft.com/en-us/windows/win32/api/ncrypt/nf-ncrypt-ncryptcreateclaim
26. https://learn.microsoft.com/en-us/windows-server/identity/ad-ds/manage/component-updates/tpm-key-attestation
