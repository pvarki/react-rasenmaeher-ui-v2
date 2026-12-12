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
   the client certificate again. The CryptPad server also closes every WebSocket
   after 59 s (`docker/cryptpad/recheck-websocket.patch` in pvarki/cryptpad) so
   that the reconnect checks the certificate again. The app opens a new TLS
   connection at least once a minute.
3. **WebKitGTK drops a client certificate request on a WebSocket connection.**
   It never reaches the app. WebKit's network process logs
   `GTask soup_tls_interaction_request_certificate_async … finalized without ever returning`,
   and the handshake hangs or closes with 1006.
4. **TPM works only when the WebSocket resumes an earlier TLS session** that
   already carried the certificate. This is our best explanation and is not
   proven.

The app can't fix this: WebKitGTK 4.1 has no API to give a WebSocket a
certificate up front.

## Rejected: drop the client certificate on the WebSocket (8 December 2026)

The first version of this handoff asked to serve `/cryptpad_websocket` without a
client certificate, saying that CryptPad authenticates users inside the
WebSocket protocol. **That is wrong, and anonymous writes are not acceptable.**

- Anyone with a WebSocket connection can create CryptPad channels and write to
  them. Only some RPCs (uploads, pinning) are signed with a user key.
- CryptPad's only anonymous settings, `disableAnonymousPadCreation` and
  `disableAnonymousStore`, are client-side `AppConfig` values. A raw WebSocket
  client ignores them. The server has no setting that refuses anonymous writes.
- Making the certificate optional on `cryptpad.<domain>` would not help anyway.
  Its TLS option is already `mtls-optional` (`VerifyClientCertIfGiven`), which
  still sends the CertificateRequest that WebKitGTK hangs on. Every host of the
  `mtls-tls` certificate must keep that one option, or browsers get 421.

A route `Host(<domain>) && Path(/cryptpad_websocket)` without a certificate
check was tried on wanted-prawn and oriented-moose. It upgraded without a
certificate (101). It was removed from both again the same day.

## Proposed fix: a WebSocket ticket cookie

Serve the WebSocket on a host whose TLS does not ask for a client certificate.
Allow a connection there only with a short-lived ticket that rmapi gives out
behind mTLS. Each WebSocket connection is checked against the certificate's
current status, as now.

### Flow

1. The browser loads a CryptPad page from `cryptpad.<domain>` over mTLS. Each
   page loads `/api/config` before it opens the WebSocket.
2. On `cryptpad.<domain>/api/config`, after `mtls-chain`, a `forwardAuth`
   middleware `cryptpad-ws-ticket` calls rmapi
   `GET /api/v1/internal/cryptpad-ws/ticket` with `X-Forwarded-Tls-Client-Cert`.
   rmapi answers 200 with:
   `Set-Cookie: od_cpws=<jwt>; Domain=<domain>; Path=/cryptpad_websocket; Secure; HttpOnly; SameSite=Strict; Max-Age=86400`.
   The middleware has `addAuthCookiesToResponse: [od_cpws]`, so Traefik adds the
   cookie to the CryptPad response (forwardAuth option, Traefik ≥ 3.1; servers
   run v3.7.19).
3. CryptPad's `ApiConfig.websocketPath` is `wss://<domain>/cryptpad_websocket`
   (`CRYPTPAD_WEBSOCKET_URL`, see below). `<domain>` uses the `public-tls`
   certificate with the default TLS option, so there is no CertificateRequest.
   The browser sends the cookie: same site, path matches.
4. On `Host(<domain>) && Path(/cryptpad_websocket)`, a `forwardAuth` middleware
   `cryptpad-ws-check` calls rmapi `GET /api/v1/internal/cryptpad-ws/check` with
   `Cookie` and `Origin`. rmapi answers 200 only if:
   - the JWT signature is valid, `aud` is `cryptpad-ws` and `exp` is not past;
   - `Origin` is `https://cryptpad.<domain>`;
   - `lookup_status(serial)` for the serial in the JWT is `GOOD`.
     Otherwise it answers 403, which Traefik returns to the client.
5. After 59 s the server closes the socket with 1012, and the client reconnects
   at once. Step 4 runs again, so a revoked certificate loses the WebSocket
   within a minute, the same as now.

### What the ticket guarantees

- Only someone who presented a valid client certificate in the last 24 h can
  open the WebSocket, and only while that certificate is still `GOOD`.
- `HttpOnly` and the `/cryptpad_websocket` path keep the cookie away from page
  scripts and from other paths on `<domain>` and its subdomains.
- `SameSite=Strict` and the `Origin` check stop another site's page from opening
  the WebSocket with the user's cookie.
- A stolen cookie works only until `exp` and only while its certificate is
  `GOOD`. It is not tied to the TLS connection. This is the remaining gap
  compared with mTLS on the WebSocket.

### Changes per repository

**pvarki/python-rasenmaeher-api**: new router next to
`web/api/internal/callsign_validity.py`, mounted under `/api/v1/internal/cryptpad-ws`:

- `ticket`: reuse `parse_leaf`, `common_name` and `lookup_status`. If the
  certificate is `GOOD`, issue a JWT with `Issuer.singleton()`: `sub` = callsign,
  `serial` = certificate serial as a string, `aud` = `cryptpad-ws`, lifetime
  24 h. Check how `Issuer.issue` sets the lifetime. Set the cookie `Domain`
  from `X-Forwarded-Host` without its first label (`cryptpad.<domain>` →
  `<domain>`), or from a setting if rmapi has the deployment domain.
- `check`: decode with `Verifier.singleton()`, then the checks in step 4. Answer
  200 with an empty body, or 403.
- Tests: valid ticket, expired, wrong `aud`, bad signature, wrong `Origin`,
  revoked serial, missing cookie.

**pvarki/opendefence-platform** (`k8s/traefik/middleware/base/`,
`k8s/app-cryptpad/overlays/{cloud,local}/`):

- Middleware `cryptpad-ws-ticket` (forwardAuth to the ticket URL,
  `authRequestHeaders: [X-Forwarded-Tls-Client-Cert, X-Forwarded-Host]`,
  `addAuthCookiesToResponse: [od_cpws]`).
- Middleware `cryptpad-ws-check` (forwardAuth to the check URL,
  `authRequestHeaders: [Cookie, Origin]`).
- IngressRoute route `Host(cryptpad.<domain>) && Path(/api/config)`, priority
  110, middlewares `mtls-chain` then `cryptpad-ws-ticket`, TLS option
  `mtls-optional`.
- IngressRoute `cryptpad-websocket`: `Host(<domain>) && Path(/cryptpad_websocket)`,
  priority 200, middleware `cryptpad-ws-check`, TLS store `default` (as
  `rmui`).
- `CRYPTPAD_WEBSOCKET_URL=wss://<domain>/cryptpad_websocket` in `cryptpad-config`,
  and the new cryptpad-server image tag.
- Check that the `rmapi-internal` linkerd AuthorizationPolicy lets Traefik reach
  the new paths.
- `docs/endpoints.md`: the CryptPad WebSocket on `<domain>`.
- `tests/policy/check_ingress_mtls.py` passes as is: the new mTLS route has the
  chain, and `<domain>` is on `public-tls`.

**pvarki/cryptpad**: `config/infra.js` sets `externalWebsocketURL` from
`CRYPTPAD_WEBSOCKET_URL`; unset, nothing changes. Done locally on branch
`fix/cryptpad-websocket-url` (commit `fc30eea`, image version
`2026.10.0+261208`), not pushed.

The opendefence-platform branch `fix/cryptpad-websocket-public-host` (commit
`b683ac3`, local only) has the rejected open route. Do not push it; reuse only
the `CRYPTPAD_WEBSOCKET_URL` lines.

### Open points

- Check that every CryptPad page loads `/api/config` from `cryptpad.<domain>`
  before it opens the WebSocket. If not, put `cryptpad-ws-ticket` on the whole
  `cryptpad-main` route. That costs one more rmapi call per request.
- A tab open longer than 24 h without a reload loses the WebSocket at the next
  59 s reconnect. Choose the lifetime, or refresh the cookie on another CryptPad
  request the client makes regularly.
- Check that WebKitGTK sends cookies on the WebSocket handshake. libsoup uses
  the network process cookie jar, so it should.

## How to verify

```sh
D=<domain>
WS=(-H "Connection: Upgrade" -H "Upgrade: websocket" -H "Sec-WebSocket-Version: 13"
    -H "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==" -H "Origin: https://cryptpad.$D")
# no CertificateRequest on the base host (expect 0)
echo | openssl s_client -connect $D:443 -servername $D -alpn http/1.1 -msg 2>&1 | grep -c CertificateRequest
# no ticket: refused (expect 403)
curl --http1.1 -sS -m 6 -o /dev/null -w "%{http_code}\n" "${WS[@]}" https://$D/cryptpad_websocket
# ticket from an mTLS request, then the WebSocket (expect 101; curl then times out on the open socket)
curl -sS -c jar --cert user.pem --key user.key -o /dev/null https://cryptpad.$D/api/config
curl --http1.1 -sS -m 6 -b jar -o /dev/null -w "%{http_code}\n" "${WS[@]}" https://$D/cryptpad_websocket
# wrong Origin with a valid ticket (expect 403)
curl --http1.1 -sS -m 6 -b jar -o /dev/null -w "%{http_code}\n" "${WS[@]/cryptpad.$D/evil.example}" https://$D/cryptpad_websocket
# the rest of CryptPad still needs the certificate (expect 403)
curl -sS -m 6 -o /dev/null -w "%{http_code}\n" https://cryptpad.$D/
curl --http1.1 -sS -m 6 -o /dev/null -w "%{http_code}\n" "${WS[@]}" https://cryptpad.$D/cryptpad_websocket
```

Then revoke the test user's certificate and check that the WebSocket stays
closed after the next reconnect (within about a minute).

Then in the Linux desktop app, open a deployment with a YubiKey device key,
open CryptPad, and check that it stays connected for several minutes (several
59 s reconnects).
