#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""What the modules call, for tests: Harvest, Hasura, the scanner services, AWS SNS and SES, and a mail server.

    standins.py serve HTTP_PORT MAIL_PORT DATABASE_PORT
    standins.py forward TARGET_HOST PORT..

It answers each address with a plain success, and keeps what it got:

    GET    /_log[?since=N]   requests and mails, the newest last
    DELETE /_log             forgets them
    PUT    /_answer          {"path": "/verify-application", "status": 200, "body": {..}} is the answer from now on
    DELETE /_answer          the answers of the beginning

`serve` also passes DATABASE_PORT on to the PostgreSQL of this machine, which other containers cannot reach.
"""

import email
import email.policy
import json
import re
import socket
import socketserver
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qsl, urlsplit

LARGEST = 32 * 1024 * 1024
KEPT = 2000

lock = threading.Lock()
entries = []
answers = {}
count = 0


def keep(entry):
    global count
    with lock:
        count += 1
        entries.append({"n": count, "at": time.time(), **entry})
        del entries[:-KEPT]


ELECTION = "aaaaaaaa-0000-4000-8000-000000000001"
AREA = "bbbbbbbb-0000-4000-8000-000000000001"


def graphql(body):
    query = body.get("query", "") if isinstance(body, dict) else ""
    if "sequent_backend_area_contest" in query:
        row = {"area_id": AREA, "contest_id": "c1", "contest": {"election_id": ELECTION}}
        return {"data": {"sequent_backend_area_contest": [row]}}
    return {"data": {"sequent_backend_election": [{"id": ELECTION, "external_id": "election-1"}]}}


def usual(path, body):
    """(status, type, answer) of a service that is content."""
    if path == "/v1/graphql":
        return 200, graphql(body)
    if path == "/messages/send":
        return 200, {"attempt_state": "ACCEPTED", "message_id": "m-1"}
    if path == "/manual-verification-authority":
        return 204, None
    if path.endswith("/certificate-authorities/pem"):
        return 404, {"error": "no authorities"}
    if path.endswith("/policy"):
        return 200, {"network_data_policy": "forensic-store"}
    if path.startswith("/internal/") or "signin" in path:
        return 204, None
    return 200, {}


def aws(form):
    action = form.get("Action", "")
    return (
        f'<{action}Response xmlns="http://sns.amazonaws.com/doc/2010-03-31/"><{action}Result>'
        f"<MessageId>00000000-0000-4000-8000-000000000000</MessageId></{action}Result>"
        f"<ResponseMetadata><RequestId>r</RequestId></ResponseMetadata></{action}Response>"
    )


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def reply(self, status, body=None, kind="application/json"):
        data = b"" if body is None else body.encode() if isinstance(body, str) else json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", kind)
        if status != 204:
            self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        if status != 204:
            self.wfile.write(data)

    def body(self):
        if self.headers.get("Transfer-Encoding", "").lower() == "chunked":
            data = b""
            while size := int(self.rfile.readline().split(b";")[0], 16):
                data += self.rfile.read(size)
                self.rfile.readline()
                if len(data) > LARGEST:
                    raise ValueError("too large")
            self.rfile.readline()
            return data
        return self.rfile.read(min(int(self.headers.get("Content-Length") or 0), LARGEST))

    def handle_any(self):
        address = urlsplit(self.path)
        raw = self.body()
        if address.path == "/_log":
            return self.own_log(address)
        if address.path == "/_answer":
            return self.own_answer(raw)
        kind = self.headers.get("Content-Type", "")
        text = raw.decode("utf-8", "replace")
        form = dict(parse_qsl(text)) if "form-urlencoded" in kind else None
        try:
            body = form if form is not None else json.loads(text) if text else None
        except ValueError:
            body = text[:20000]
        headers = {k.lower(): v for k, v in self.headers.items()}
        # Whether there was a token matters to a test, the token does not
        if "authorization" in headers:
            headers["authorization"] = headers["authorization"].split(" ")[0] + " ..."
        keep({"kind": "http", "method": self.command, "path": address.path, "query": address.query,
              "headers": headers, "body": body})
        with lock:
            fixed = answers.get(address.path)
        if fixed:
            time.sleep(fixed.get("delay", 0))
            return self.reply(fixed.get("status", 200), fixed.get("body"), fixed.get("type", "application/json"))
        if form and "Action" in form:
            return self.reply(200, aws(form), "text/xml")
        status, answer = usual(address.path, body)
        return self.reply(status, answer)

    do_GET = do_POST = do_PUT = do_DELETE = do_PATCH = handle_any

    def own_log(self, address):
        global count
        with lock:
            if self.command == "DELETE":
                entries.clear()
                return self.reply(204)
            since = int(dict(parse_qsl(address.query)).get("since", 0))
            found = [e for e in entries if e["n"] > since]
        return self.reply(200, {"last": count, "entries": found})

    def own_answer(self, raw):
        with lock:
            if self.command == "DELETE":
                answers.clear()
            else:
                wanted = json.loads(raw)
                answers[wanted["path"]] = wanted
        return self.reply(204)


class Mail(socketserver.StreamRequestHandler):
    """As much of SMTP as a client needs to hand over a mail."""

    def say(self, line):
        self.wfile.write(line.encode() + b"\r\n")

    def handle(self):
        self.say("220 stand-in ESMTP")
        to = []
        while line := self.rfile.readline(4096):
            word = line.strip().decode("utf-8", "replace")
            verb = word[:4].upper()
            if verb == "EHLO":
                self.wfile.write(b"250-stand-in\r\n250-8BITMIME\r\n250 SMTPUTF8\r\n")
            elif verb == "RCPT":
                to += re.findall(r"<([^>]*)>", word)
                self.say("250 ok")
            elif verb == "DATA":
                self.say("354 go on")
                self.take(to)
                to = []
                self.say("250 taken")
            elif verb == "QUIT":
                self.say("221 bye")
                return
            else:
                self.say("250 ok")

    def take(self, to):
        data = b""
        while (line := self.rfile.readline()) and line.rstrip(b"\r\n") != b"." and len(data) < LARGEST:
            data += line[1:] if line.startswith(b"..") else line
        message = email.message_from_bytes(data, policy=email.policy.default)
        parts = {"text/plain": "", "text/html": ""}
        for part in message.walk():
            if part.get_content_type() in parts:
                parts[part.get_content_type()] += part.get_content()
        keep({"kind": "mail", "to": to, "from": str(message["From"]), "subject": str(message["Subject"]),
              "text": parts["text/plain"], "html": parts["text/html"]})


class Threads(socketserver.ThreadingTCPServer):
    allow_reuse_address = True
    daemon_threads = True


def forwarder(host, port):
    class Forward(socketserver.BaseRequestHandler):
        def handle(self):
            try:
                there = socket.create_connection((host, port), 5)
            except OSError:
                return
            there.settimeout(None)
            back = threading.Thread(target=pump, args=(there, self.request), daemon=True)
            back.start()
            pump(self.request, there)
            back.join()
            there.close()

    return Forward


def pump(source, target):
    try:
        while data := source.recv(65536):
            target.sendall(data)
    except OSError:
        pass
    try:
        target.shutdown(socket.SHUT_WR)
    except OSError:
        pass


def main(args):
    if args[0] == "serve":
        http, mail, database = map(int, args[1:4])
        servers = [ThreadingHTTPServer(("0.0.0.0", http), Handler), Threads(("0.0.0.0", mail), Mail),
                   Threads(("0.0.0.0", database), forwarder("localhost", 5432))]
    else:
        servers = [Threads(("127.0.0.1", int(p)), forwarder(args[1], int(p))) for p in args[2:]]
    for server in servers[1:]:
        threading.Thread(target=server.serve_forever, daemon=True).start()
    servers[0].serve_forever()


main(sys.argv[1:])
