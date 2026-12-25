#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""The built portals, each at a port of its own, and what else their pages ask for.

    serve.py FOLDER SERVER GRAPHQL

    18220  FOLDER/admin     the admin portal, with settings for this stack
    18221  FOLDER/voting    the voting portal, the same
    18222  /public/certs.json: the keys of all realms of SERVER, for Hasura; Windmill publishes that file in the platform.
           Everything else there is empty, like the bucket for public files of a new environment.
           /calls: what was asked for there, for tests
"""

import json
import mimetypes
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import unquote, urlsplit
from urllib.request import urlopen

FOLDER, SERVER, GRAPHQL = Path(sys.argv[1]).resolve(), sys.argv[2], sys.argv[3]
TENANT = "90505c8a-23a9-4cdf-a26b-4e19f6a097d5"
EVENT = "33f18502-a67c-4853-8333-a58630663559"
REALMS = [f"tenant-{TENANT}", f"tenant-{TENANT}-event-{EVENT}"]
SETTINGS = {
    "KEYCLOAK_URL": f"{SERVER}/",
    "HASURA_URL": GRAPHQL,
    "PUBLIC_BUCKET_URL": "http://localhost:18222/public/",
    "VOTING_PORTAL_URL": "http://localhost:18221",
    "DEFAULT_TENANT_ID": TENANT,
    "DEFAULT_EVENT_ID": EVENT,
}
mimetypes.add_type("application/wasm", ".wasm")
mimetypes.add_type("text/javascript", ".js")
calls = []


class Answers(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def reply(self, status, body, kind="application/json"):
        data = body if isinstance(body, bytes) else json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Access-Control-Allow-Origin", "*")
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(data)

    def do_HEAD(self):
        self.do_GET()


def portal(name):
    root = FOLDER / name
    settings = json.dumps(json.loads((root / "global-settings.json").read_text()) | SETTINGS).encode()

    class Portal(Answers):
        def do_GET(self):
            path = unquote(urlsplit(self.path).path).lstrip("/")
            if path.endswith("global-settings.json"):
                return self.reply(200, settings)
            file = (root / path).resolve()
            # Any other address is one of the application's own
            if not file.is_relative_to(root) or not file.is_file():
                file = root / "index.html"
            self.reply(200, file.read_bytes(), mimetypes.guess_type(file.name)[0] or "application/octet-stream")

    return Portal


def keys():
    found = {}
    for realm in REALMS:
        with urlopen(f"{SERVER}/realms/{realm}/protocol/openid-connect/certs", timeout=5) as answer:
            found |= {key["kid"]: key for key in json.load(answer)["keys"] if key.get("use") == "sig"}
    return {"keys": list(found.values())}


class Public(Answers):
    def do_GET(self):
        path = urlsplit(self.path).path
        if path == "/calls":
            return self.reply(200, calls)
        calls.append({"at": time.time(), "path": path})
        if path == "/public/certs.json":
            return self.reply(200, keys())
        self.reply(404, {"error": "no such file"})


for port, handler in ((18221, portal("voting")), (18222, Public)):
    threading.Thread(target=ThreadingHTTPServer(("0.0.0.0", port), handler).serve_forever, daemon=True).start()
ThreadingHTTPServer(("0.0.0.0", 18220), portal("admin")).serve_forever()
