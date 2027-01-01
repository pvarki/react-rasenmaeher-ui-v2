# CryptoTokenKit session test

This lab uses two separate iOS apps and one smart card extension. It does not change the OpenDefence app.

Use a development iPhone with Developer Mode, Xcode, Python 3 and Homebrew OpenSSL 3.
Use a signing account for the configured team and app IDs.
Disconnect the PIV card before installation.
Run the command from this directory.

```sh
./test-device DEVICE_ID
```

Connect the card when the script asks.
Keep the phone unlocked.
Do not enter a PIN.
After the test, disconnect the card.
Delete Lab Peer and Lab Sponsor.

The card starts the extension. The lab sends no PIV signing or PIN commands.
The script generates a temporary P-384 key and a loopback server identity.
The generated Swift files contain test secrets. Keep them out of Git.
The extension accepts one fixed control digest from any client.
This lets Peer verify a signature before the test.
Never use this control with a real key.

## Authorization

1. Sponsor puts a random proof and the test key tag in the private Keychain group.
2. Sponsor requests a signature of that proof with the token key.
3. The extension checks the proof and its age. It deletes the matching record.
4. Only that token session gets one signature for the next three seconds.
5. The extension clears the grant before it attempts the signature.

The extension exposes only one key. The grant belongs to the session.
It does not identify a bundle or a TLS host.
Another request in the same session can consume it.
A second proof in the same session replaces the first grant.
A production implementation must also bind the grant to the selected slot and certificate.
It must handle parallel challenges, cancellation and PIN or touch policies.
Signing the proof with a physical key could require an extra touch.

## Device result

On 2027-01-01, Peer verified the control signature.
iOS denied access to the private group with status -34018.
The extension recorded separate sessions for Sponsor and Peer.
Peer received 80 denials in 80 attempts.
Sponsor verified three direct signatures. Replay and use after expiry failed.
Peer made 1, 6 and 5 attempts during those three grants.
The test delayed each WebKit credential response by one second.
Peer made six attempts during each of two WebKit grants.
The loopback server verified the client and WebKit loaded the page.

Run `python3 verify.py /path/to/current` to check saved logs.
Use the common path prefix of the three files.
The check fails if a grant has no concurrent peer attempt.
