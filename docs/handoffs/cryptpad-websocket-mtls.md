# Handoff: CryptPad WebSocket fails behind mTLS in the Linux desktop app

For the agent that deploys server fixes for
[opendefence-platform#145](https://github.com/pvarki/opendefence-platform/pull/145).
Found while testing the Linux desktop app (branch `modular-ui/desktop-linux-yubikey`)
against `wanted-prawn.solution.dev.pvarki.fi`.

## Symptom

In the desktop app on Linux (WebKitGTK 2.52.6), CryptPad shows "Disconnected".
With the device key on a YubiKey it fails every time. With the TPM key it works
only in some states. Page loads on the CryptPad host work (200).

## Cause

1. **The proxy requires the client certificate on the CryptPad WebSocket.**
   Checked with curl over HTTP/1.1:
   - Without a certificate, `GET /cryptpad_websocket` with Upgrade headers returns `403 Forbidden`.
   - With a client certificate it returns `101 Switching Protocols`.
2. **A WebSocket opens its own HTTP/1.1 TLS connection**, so the proxy asks for
   the client certificate again.
3. **WebKitGTK drops a client certificate request on a WebSocket connection.**
   It never reaches the app. WebKit's network process logs
   `GTask soup_tls_interaction_request_certificate_async … finalized without ever returning`,
   and the handshake hangs or closes with 1006.
4. **TPM works only when the WebSocket resumes an earlier TLS session** that
   already carried the certificate. This is our best explanation and is not
   proven.

The app can't fix this: WebKitGTK 4.1 has no API to give a WebSocket a
certificate up front.

## Requested server fix

Don't require the client certificate at the TLS or proxy level for the
CryptPad WebSocket (`/cryptpad_websocket`).

Why this is acceptable:
- CryptPad authenticates its users inside the WebSocket protocol.
- The pages that open the WebSocket are still served only behind mTLS.

Options. The proxy looks like Traefik or another Go proxy, where client
certificate checking is set per TLS connection, i.e. per host:

- **A:** serve the WebSocket on a separate host with optional or no client
  certificate. Point CryptPad's `websocketURL` (or its equivalent) at that host.
- **B:** make the client certificate optional (`VerifyClientCertIfGiven`) on the
  CryptPad host. Enforce it in the routes or middleware of every path except
  `/cryptpad_websocket`.

Whichever you pick, keep the 403 for requests without a certificate on all
other CryptPad paths.

## How to verify

```sh
U=https://cryptpad.<domain>/cryptpad_websocket
WS=(-H "Connection: Upgrade" -H "Upgrade: websocket" -H "Sec-WebSocket-Version: 13"
    -H "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==" -H "Origin: https://cryptpad.<domain>")
curl --http1.1 -sS -m 6 -o /dev/null -w "%{http_code}\n" "${WS[@]}" "$U"   # expect 101 (was 403)
curl -sS -m 6 -o /dev/null -w "%{http_code}\n" https://cryptpad.<domain>/  # expect 403 without a cert
```

Then in the Linux desktop app, open a deployment with a YubiKey device key,
open CryptPad, and check that it stays connected.
