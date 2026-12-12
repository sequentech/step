# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

"""A test-only voter credential issuer for the configuration battery's stack.

It answers the three requests windmill's HsmCredentialSigner makes
(packages/windmill/src/services/voter_credentials.rs) over mutual TLS:

  POST /v1/keys/describe {key_id}                         -> the key record
  POST /v1/keys/create   {key_id, algorithm}              -> the key record
  POST /v1/sign          {key_id, purpose, message, key_version}
                                                          -> {key_version, signature}

The only key is "voter-credential/issuer", an Ed25519 key that make-certs.sh
made for this run; signatures are made by OpenSSL over the decoded message.
Callers must present a certificate from the run's CA whose CN is listed.

It is not an HSM: the key is an ordinary file in the run's volume, nothing
enforces non-exportability, and no vendor behaviour is modelled.

Python standard library and the openssl command only.
"""

import base64
import binascii
import http.server
import json
import os
import socket
import ssl
import subprocess
import sys
import tempfile
import threading
from pathlib import Path

KEY_ID = "voter-credential/issuer"
PURPOSE = "voter-credential"
ALGORITHM = "ed25519"
VERSION = 1
MAX_BODY = 64 * 1024


def raw_public_key(key_file):
    """The 32 raw bytes of an Ed25519 private key file's public key."""
    der = subprocess.run(
        ["openssl", "pkey", "-in", str(key_file), "-pubout", "-outform", "DER"], capture_output=True, check=True
    ).stdout
    if len(der) != 44 or not der.startswith(bytes.fromhex("302a300506032b6570032100")):
        raise ValueError("the issuer key is not an Ed25519 key")
    return der[-32:]


def sign(key_file, message):
    """OpenSSL's Ed25519 (RFC 8032) signature over the message."""
    # OpenSSL signs Ed25519 in one shot, so it reads the message from a file.
    with tempfile.NamedTemporaryFile() as unsigned:
        unsigned.write(message)
        unsigned.flush()
        signature = subprocess.run(
            ["openssl", "pkeyutl", "-sign", "-inkey", str(key_file), "-rawin", "-in", unsigned.name],
            capture_output=True, check=True,
        ).stdout  # fmt: skip
    if len(signature) != 64:
        raise ValueError("OpenSSL made no Ed25519 signature")
    return signature


class Issuer:
    def __init__(self, issuer_dir, callers):
        self.key_file = Path(issuer_dir) / "ed25519.key"
        self.callers = frozenset(callers)
        self.lock = threading.Lock()
        self.public_key = raw_public_key(self.key_file) if self.key_file.exists() else None

    def record(self):
        return {"key_id": KEY_ID, "algorithm": ALGORITHM,
                "versions": [{"version": VERSION, "state": "active", "public_key": self.public_key.hex()}]}  # fmt: skip

    def handle(self, caller, path, body):
        """(status, answer) for one request from `caller`."""
        if caller not in self.callers:
            return 403, {"error": "caller not allowed"}
        if path not in ("/v1/keys/describe", "/v1/keys/create", "/v1/sign"):
            return 404, {"error": "no such endpoint"}
        if not isinstance(body, dict):
            return 400, {"error": "the body is not a JSON object"}
        if body.get("key_id") != KEY_ID:
            return (404, {"error": "no such key"}) if path == "/v1/keys/describe" else (403, {"error": "key not allowed"})
        with self.lock:
            if path == "/v1/keys/describe":
                if not self.public_key:
                    return 404, {"error": "no such key"}
                log(f"described {KEY_ID} version {VERSION} (ed25519 {self.public_key.hex()}) for {caller}")
                return 200, self.record()
            if path == "/v1/keys/create":
                if body.get("algorithm") != ALGORITHM:
                    return 400, {"error": "only ed25519"}
                if self.public_key:
                    return 409, {"error": "the key exists"}
                subprocess.run(["openssl", "genpkey", "-algorithm", "ED25519", "-out", str(self.key_file)],
                               capture_output=True, check=True)  # fmt: skip
                self.public_key = raw_public_key(self.key_file)
                log(f"created {KEY_ID} version {VERSION} (ed25519 {self.public_key.hex()}) for {caller}")
                return 200, self.record()
        if body.get("purpose") != PURPOSE:
            return 403, {"error": "purpose not allowed"}
        if not isinstance(body.get("key_version"), int) or not isinstance(body.get("message"), str):
            return 400, {"error": "key_version and message are required"}
        if not self.public_key:
            return 404, {"error": "no such key"}
        if body["key_version"] != VERSION:
            return 409, {"error": "no such key version"}
        try:
            message = base64.b64decode(body["message"], validate=True)
        except (binascii.Error, ValueError):
            return 400, {"error": "message is not base64"}
        signature = sign(self.key_file, message)
        log(f"signed a {len(message)}-byte {PURPOSE} statement with {KEY_ID} version {VERSION} for {caller}")
        return 200, {"key_version": VERSION, "signature": base64.b64encode(signature).decode()}


def log(line):
    print(f"voter-credential-issuer: {line}", file=sys.stderr, flush=True)


class Handler(http.server.BaseHTTPRequestHandler):
    server_version = "step-e2e-test-voter-credential-issuer"

    def caller(self):
        certificate = self.connection.getpeercert() or {}
        names = [value for rdn in certificate.get("subject", ()) for key, value in rdn if key == "commonName"]
        return names[0] if len(names) == 1 else None

    def answer(self, status, body):
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_POST(self):  # noqa: N802 (http.server's name)
        length = int(self.headers.get("Content-Length") or 0)
        if length > MAX_BODY:
            return self.answer(413, {"error": "too large"})
        try:
            body = json.loads(self.rfile.read(length) or b"null")
        except ValueError:
            return self.answer(400, {"error": "the body is not JSON"})
        status, answer = self.server.issuer.handle(self.caller(), self.path, body)
        if status >= 400:
            log(f"refused {self.path} from {self.caller()}: {status} {answer['error']}")
        self.answer(status, answer)

    def do_GET(self):  # noqa: N802
        self.answer(404, {"error": "no such endpoint"})

    def log_message(self, format, *args):  # noqa: A002 (http.server's signature)
        pass


class TlsServer(http.server.ThreadingHTTPServer):
    daemon_threads = True

    def __init__(self, address, issuer, context):
        self.issuer = issuer
        self.context = context
        super().__init__(address, Handler)

    def get_request(self):
        raw, address = self.socket.accept()
        # The handshake happens in the request's thread, so a slow client
        # never holds up the others.
        return self.context.wrap_socket(raw, server_side=True, do_handshake_on_connect=False), address

    def finish_request(self, request, client_address):
        try:
            request.do_handshake()
        except (ssl.SSLError, OSError) as error:
            log(f"refused a TLS connection: {error.__class__.__name__}")
            return
        super().finish_request(request, client_address)


def make_server(address, issuer_dir, callers):
    issuer_dir = Path(issuer_dir)
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.minimum_version = ssl.TLSVersion.TLSv1_2
    context.verify_mode = ssl.CERT_REQUIRED
    context.load_cert_chain(str(issuer_dir / "issuer.pem"), str(issuer_dir / "issuer.key"))
    context.load_verify_locations(cafile=str(issuer_dir / "ca.pem"))
    return TlsServer(address, Issuer(issuer_dir, callers), context)


class Ready(http.server.BaseHTTPRequestHandler):
    def do_GET(self):  # noqa: N802
        self.send_response(200 if self.path == "/ready" else 404)
        self.send_header("Content-Length", "0")
        self.end_headers()

    def log_message(self, format, *args):  # noqa: A002
        pass


def address(value):
    host, _, port = value.rpartition(":")
    return host, int(port)


def main():
    server = make_server(address(os.environ.get("ISSUER_LISTEN", "0.0.0.0:8443")), os.environ["ISSUER_DIR"],
                         os.environ["CALLERS"].split())  # fmt: skip
    # Answers only inside the container: the healthcheck's probe.
    ready = http.server.HTTPServer(address(os.environ.get("ISSUER_READY_LISTEN", "127.0.0.1:8081")), Ready)
    threading.Thread(target=ready.serve_forever, daemon=True).start()
    key = server.issuer.public_key
    log(f"ready on {socket.gethostname()}: {KEY_ID} version {VERSION} "
        f"{'ed25519 ' + key.hex() if key else 'not made yet'}; callers {' '.join(sorted(server.issuer.callers))}")  # fmt: skip
    server.serve_forever()


if __name__ == "__main__":
    main()
