"""Synthetic RMAPI and browser routes for an isolated development fixture."""

import json
import re
import secrets
import ssl
import subprocess
import tempfile
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

HOST = "join.127.0.0.1.sslip.io:18443"
HOSTS = {HOST, "join2.127.0.0.1.sslip.io:18443"}
ENROLL = "/api/v1/enrollment"
DATA = Path("/tmp/opendefence-fixture")
ROOT = DATA / "root.pem"
ISSUER = DATA / "issuer.pem"
RECORDS: dict[tuple[str, str], tuple[bytes, int]] = {}
ADMIN_EXCHANGED: set[tuple[str, str]] = set()
CERT_CODES: dict[tuple[str, str], str] = {}


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, _format: str, *args: object) -> None:
        """Keep authorization and verification codes out of the fixture logs."""

    def send_body(self, status: int, body: bytes, content_type: str) -> None:
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def send_json(self, http_status: int, **values: object) -> None:
        self.send_body(http_status, json.dumps(values).encode(), "application/json")

    def do_POST(self) -> None:
        host = self.headers.get("Host", "")
        if host not in HOSTS:
            self.send_json(404, detail="Not found")
            return
        try:
            size = int(self.headers.get("Content-Length", "0"))
            if not 0 < size <= 16384:
                raise ValueError("Bad size")
            data = json.loads(self.rfile.read(size))
            if self.path == "/api/v1/token/code/exchange":
                self.exchange_code(host, data["code"])
                return

            admin = self.path == "/api/v1/firstuser/add-admin"
            if not admin and self.path != f"{ENROLL}/invitecode/enroll":
                self.send_json(404, detail="Not found")
                return
            callsign = data["callsign"]
            # The rule of RMAPI validate_callsign.
            if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]{1,28}[A-Za-z0-9]", callsign):
                raise ValueError("Bad callsign")
            if admin:
                bearer = re.fullmatch(
                    r"Bearer fixture\.(ADMIN[A-Z0-9]{4,24})\.token",
                    self.headers.get("Authorization", ""),
                )
                if not bearer or (host, bearer[1]) not in ADMIN_EXCHANGED:
                    self.send_json(403, detail="Forbidden")
                    return
                if (host, callsign) in RECORDS:
                    self.send_json(403, detail="Callsign reserved")
                    return
            elif data["invite_code"] != "FIXTURE":
                self.send_json(404, detail="Invite code not found")
                return
            elif (host, callsign) in RECORDS:
                self.send_json(400, detail="Error. callsign/callsign already taken.")
                return
            cert = sign(callsign, data["csr"])
        except (TypeError, ValueError, KeyError, subprocess.CalledProcessError):
            self.send_json(400, detail="Invalid fixture enrollment request")
            return
        RECORDS[host, callsign] = (cert, 2 if admin else 0)
        if admin:
            exchange = "CERT" + secrets.token_hex(12)
            CERT_CODES[host, exchange] = callsign
            self.send_json(200, admin_added=True, jwt_exchange_code=exchange)
        else:
            self.send_json(
                200,
                callsign=callsign,
                approvecode="TESTCODE",
                jwt=f"fixture.{callsign}.token",
            )

    def exchange_code(self, host: str, code: str) -> None:
        if (
            re.fullmatch(r"ADMIN[A-Z0-9]{4,24}", code)
            and (host, code) not in ADMIN_EXCHANGED
        ):
            ADMIN_EXCHANGED.add((host, code))
            self.send_json(200, jwt=f"fixture.{code}.token")
        elif callsign := CERT_CODES.pop((host, code), None):
            self.send_json(200, jwt=f"fixture.{callsign}.token")
        else:
            self.send_json(403, detail="Not authenticated")

    def do_GET(self) -> None:
        host = self.headers.get("Host", "")
        if host.startswith("mtls.") and host[5:] in HOSTS:
            self.browser(host[5:])
            return
        if host not in HOSTS:
            self.send_json(403, detail="Unexpected authority")
            return
        target = urlsplit(self.path)
        if self.path == "/ca/public/root_ca.pem":
            self.send_body(200, ROOT.read_bytes(), "application/x-x509-ca-cert")
            return
        if self.path == "/manifest.json":
            theme = "fdf" if host == HOST else "default"
            self.send_json(200, ASSETS_DIR=f"/themes/{theme}/assets/")
            return

        if self.path == "/api/v1/healthcheck":
            self.send_json(200, deployment=host.split(".")[0])
            return

        query = parse_qs(target.query)
        if target.path == "/api/v1/firstuser/check-code":
            code = query.get("temp_admin_code", [""])[0]
            if (host, code) in ADMIN_EXCHANGED:
                self.send_json(403, detail="Code already used")
            else:
                self.send_json(
                    200, code_ok=bool(re.fullmatch(r"ADMIN[A-Z0-9]{4,24}", code))
                )
            return
        if target.path == f"{ENROLL}/invitecode":
            self.send_json(
                200, invitecode_is_active=query.get("invitecode") == ["FIXTURE"]
            )
            return
        token = self.headers.get("Authorization", "")
        match = re.fullmatch(r"Bearer fixture\.([a-zA-Z0-9]{3,30})\.token", token)
        if not match or (host, match[1]) not in RECORDS:
            self.send_json(403, detail="Not authenticated")
            return

        callsign = match[1]
        cert, polls = RECORDS[host, callsign]
        if target.path == f"{ENROLL}/have-i-been-accepted":
            RECORDS[host, callsign] = (cert, polls + 1)
            self.send_json(200, have_i_been_accepted=polls >= 1)
        elif target.path == f"{ENROLL}/status" and parse_qs(target.query) == {
            "callsign": [callsign]
        }:
            self.send_json(200, status=int(polls >= 2), callsign=callsign)
        elif self.path == f"/api/v1/enduserpfx/{callsign}.pem" and polls >= 2:
            self.send_body(200, cert, "application/x-pem-file")
        else:
            self.send_json(404, detail="Not found")

    def browser(self, host: str) -> None:
        certificate = self.connection.getpeercert() or {}
        subject = dict(
            value for group in certificate.get("subject", ()) for value in group
        )
        callsign = subject.get("commonName")
        if (
            not callsign
            or (host, callsign) not in RECORDS
            or self.headers.get("Authorization")
        ):
            self.send_json(403, detail="Client certificate required")
        elif self.path == "/api/v1/check-auth/mtls":
            self.send_json(200, CN=callsign)
        elif urlsplit(self.path).path == "/":
            body = f"<!doctype html><title>OpenDefence fixture</title><h1>Authenticated as {callsign}</h1>"
            self.send_body(200, body.encode(), "text/html; charset=utf-8")
        else:
            self.send_json(404, detail="Not found")


def sign(callsign: str, csr: str) -> bytes:
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory) / "client.csr"
        path.write_text(csr, encoding="ascii")
        verification = subprocess.run(
            [
                "openssl",
                "req",
                "-in",
                str(path),
                "-verify",
                "-noout",
                "-subject",
                "-nameopt",
                "RFC2253",
            ],
            capture_output=True,
            check=True,
            text=True,
        )
        report = (verification.stdout + verification.stderr).splitlines()
        if (
            not any("verify OK" in line for line in report)
            or f"subject=CN={callsign}" not in report
        ):
            raise ValueError("The CSR signature or subject is invalid")
        return (
            subprocess.run(
                [
                    "openssl",
                    "x509",
                    "-req",
                    "-in",
                    str(path),
                    "-copy_extensions",
                    "copy",
                    "-CA",
                    str(ISSUER),
                    "-CAkey",
                    str(DATA / "issuer.key"),
                    "-set_serial",
                    f"0x{secrets.token_hex(16)}",
                    "-days",
                    "1",
                ],
                capture_output=True,
                check=True,
            ).stdout
            + ISSUER.read_bytes()
        )


if __name__ == "__main__":
    tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    tls.load_cert_chain(DATA / "server.pem", DATA / "server.key")
    tls.load_verify_locations(ROOT)
    # The desktop app on macOS sends the leaf only, as the deployments expect.
    tls.load_verify_locations(ISSUER)
    tls.verify_flags |= ssl.VERIFY_X509_PARTIAL_CHAIN
    tls.verify_mode = ssl.CERT_OPTIONAL
    server = ThreadingHTTPServer(("0.0.0.0", 8443), Handler)
    server.socket = tls.wrap_socket(server.socket, server_side=True)
    server.serve_forever()
