# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

"""The test voter credential issuer, over real mTLS on the loopback: the
protocol windmill's HsmCredentialSigner speaks (services/voter_credentials.rs),
real Ed25519 signatures checked with OpenSSL, and the refusals."""

import base64
import http.client
import json
import os
import shutil
import ssl
import subprocess
import tempfile
import threading
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
KEY_ID = "voter-credential/issuer"
PURPOSE = "voter-credential"
HOST = "voter-credential-issuer"


@unittest.skipUnless(shutil.which("openssl"), "needs the openssl command")
class IssuerTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        from scripts.e2e.credential_issuer import issuer

        cls.issuer = issuer
        cls.directory = tempfile.TemporaryDirectory()
        root = Path(cls.directory.name)
        cls.dirs = {name: root / name for name in ("issuer", "clients", "public")}
        environment = {**os.environ, "ISSUER_DIR": str(cls.dirs["issuer"]), "CLIENTS_DIR": str(cls.dirs["clients"]),
                       "PUBLIC_DIR": str(cls.dirs["public"]), "CALLERS": "harvest windmill intruder",
                       "ISSUER_HOST": HOST}  # fmt: skip
        subprocess.run(["sh", str(HERE / "make-certs.sh")], env=environment, check=True, capture_output=True)
        # A second CA and caller the issuer must not trust.
        stranger = root / "stranger"
        subprocess.run(["sh", str(HERE / "make-certs.sh")], check=True, capture_output=True,
                       env={**environment, "ISSUER_DIR": str(stranger / "i"), "CLIENTS_DIR": str(stranger / "c"),
                            "PUBLIC_DIR": str(stranger / "p")})  # fmt: skip
        cls.stranger = stranger / "c"
        cls.server = issuer.make_server(
            ("127.0.0.1", 0), issuer_dir=cls.dirs["issuer"], callers={"harvest", "windmill"}
        )
        cls.thread = threading.Thread(target=cls.server.serve_forever, daemon=True)
        cls.thread.start()

    @classmethod
    def tearDownClass(cls):
        cls.server.shutdown()
        cls.server.server_close()
        cls.directory.cleanup()

    def post(self, path, body, caller="windmill", clients=None, ca=None):
        clients = clients or self.dirs["clients"]
        context = ssl.create_default_context(cafile=str(ca or self.dirs["clients"] / "ca.pem"))
        context.load_cert_chain(str(clients / f"{caller}.pem"), str(clients / f"{caller}.key"))
        connection = http.client.HTTPSConnection("127.0.0.1", self.server.server_address[1], context=context)
        connection.sock = context.wrap_socket(
            __import__("socket").create_connection(("127.0.0.1", self.server.server_address[1])), server_hostname=HOST
        )
        try:
            connection.request("POST", path, json.dumps(body), {"Content-Type": "application/json"})
            response = connection.getresponse()
            return response.status, json.loads(response.read() or b"null")
        finally:
            connection.close()

    def verify(self, public_hex, message, signature):
        with tempfile.TemporaryDirectory() as directory:
            der = bytes.fromhex("302a300506032b6570032100") + bytes.fromhex(public_hex)
            key = Path(directory) / "key.der"
            key.write_bytes(der)
            signed = Path(directory) / "signature"
            signed.write_bytes(signature)
            unsigned = Path(directory) / "message"
            unsigned.write_bytes(message)
            result = subprocess.run(
                ["openssl", "pkeyutl", "-verify", "-pubin", "-keyform", "DER", "-inkey", str(key), "-rawin",
                 "-in", str(unsigned), "-sigfile", str(signed)], capture_output=True, check=False,
            )  # fmt: skip
            return result.returncode == 0

    def test_describe_returns_the_provisioned_active_key(self):
        status, record = self.post("/v1/keys/describe", {"key_id": KEY_ID})
        self.assertEqual(status, 200)
        (version,) = record["versions"]
        self.assertEqual((version["version"], version["state"]), (1, "active"))
        self.assertEqual(version["public_key"], (self.dirs["public"] / "public-key.hex").read_text())
        self.assertEqual(
            base64.b64decode((self.dirs["public"] / "public-key.b64").read_text()), bytes.fromhex(version["public_key"])
        )

    def test_create_of_the_provisioned_key_is_refused_and_describe_still_answers(self):
        status, _ = self.post("/v1/keys/create", {"key_id": KEY_ID, "algorithm": "ed25519"}, caller="harvest")
        self.assertEqual(status, 409)
        self.assertEqual(self.post("/v1/keys/describe", {"key_id": KEY_ID}, caller="harvest")[0], 200)

    def test_sign_makes_a_real_ed25519_signature_over_the_message(self):
        public = self.post("/v1/keys/describe", {"key_id": KEY_ID})[1]["versions"][0]["public_key"]
        message = b"statement bytes \x00\x01\xff"
        status, signed = self.post("/v1/sign", {"key_id": KEY_ID, "purpose": PURPOSE, "key_version": 1,
                                                "message": base64.b64encode(message).decode()})  # fmt: skip
        self.assertEqual(status, 200)
        self.assertEqual(signed["key_version"], 1)
        signature = base64.b64decode(signed["signature"])
        self.assertEqual(len(signature), 64)
        self.assertTrue(self.verify(public, message, signature))
        self.assertFalse(self.verify(public, message + b"x", signature))

    def test_requests_outside_the_issuer_key_purpose_and_version_are_refused(self):
        message = base64.b64encode(b"m").decode()
        for body, expected in (
            ({"key_id": "other", "purpose": PURPOSE, "key_version": 1, "message": message}, 403),
            ({"key_id": KEY_ID, "purpose": "other", "key_version": 1, "message": message}, 403),
            ({"key_id": KEY_ID, "purpose": PURPOSE, "key_version": 2, "message": message}, 409),
            ({"key_id": KEY_ID, "purpose": PURPOSE, "key_version": 1, "message": "not base64!"}, 400),
            ({"key_id": KEY_ID, "purpose": PURPOSE, "message": message}, 400),
        ):
            with self.subTest(body=body):
                self.assertEqual(self.post("/v1/sign", body)[0], expected)
        self.assertEqual(self.post("/v1/keys/describe", {"key_id": "other"})[0], 404)
        self.assertEqual(self.post("/v1/unknown", {})[0], 404)

    def test_a_caller_outside_the_list_or_the_ca_is_refused(self):
        with self.assertRaises((ssl.SSLError, ConnectionError, OSError)):
            self.post("/v1/keys/describe", {"key_id": KEY_ID}, clients=self.stranger)
        # A client certificate of the right CA whose name is not a listed caller.
        self.assertEqual(self.post("/v1/keys/describe", {"key_id": KEY_ID}, caller="intruder")[0], 403)
        # The issuer's server certificate is no client certificate.
        with self.assertRaises(ssl.SSLError):
            self.post("/v1/keys/describe", {"key_id": KEY_ID}, caller="issuer", clients=self.dirs["issuer"])

    def test_a_client_without_a_certificate_is_refused(self):
        context = ssl.create_default_context(cafile=str(self.dirs["clients"] / "ca.pem"))
        import socket

        with self.assertRaises((ssl.SSLError, ConnectionError, OSError)):
            with socket.create_connection(("127.0.0.1", self.server.server_address[1])) as raw:
                with context.wrap_socket(raw, server_hostname=HOST) as tls:
                    tls.sendall(b"POST /v1/keys/describe HTTP/1.1\r\nHost: x\r\nContent-Length: 2\r\n\r\n{}")
                    if not tls.recv(1):
                        raise ConnectionError("closed")

    def test_the_certificate_set_is_made_once_and_holds_no_ca_key(self):
        before = (self.dirs["public"] / "public-key.hex").read_text()
        environment = {**os.environ, "ISSUER_DIR": str(self.dirs["issuer"]), "CLIENTS_DIR": str(self.dirs["clients"]),
                       "PUBLIC_DIR": str(self.dirs["public"]), "CALLERS": "harvest windmill intruder",
                       "ISSUER_HOST": HOST}  # fmt: skip
        subprocess.run(["sh", str(HERE / "make-certs.sh")], env=environment, check=True, capture_output=True)
        self.assertEqual((self.dirs["public"] / "public-key.hex").read_text(), before)
        files = {p.name for d in self.dirs.values() for p in d.iterdir()}
        self.assertNotIn("ca.key", files)
        self.assertEqual({p.name for p in self.dirs["public"].iterdir()}, {"ca.pem", "public-key.hex", "public-key.b64"})
        self.assertNotIn("ed25519.key", {p.name for p in self.dirs["clients"].iterdir()})


if __name__ == "__main__":
    unittest.main()
