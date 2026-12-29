# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""A voting stack in one HTTP server: Keycloak with a SAML broker, Hasura and the publication files."""
import base64
import json
import re
import threading
import time
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

TENANT = "11111111-1111-4111-8111-111111111111"
EVENT = "22222222-2222-4222-8222-222222222222"
ELECTIONS = ("33333333-3333-4333-8333-333333333333", "44444444-4444-4444-8444-444444444444")
REALM = f"tenant-{TENANT}-event-{EVENT}"
IDP = "yourcompany-idp"


def b64(data):
    return base64.urlsafe_b64encode(json.dumps(data).encode()).rstrip(b"=").decode()


def jwt(**claims):
    return f"e30.{b64({'exp': time.time() + 900, **claims})}.sig"


class FakeStack:
    def __init__(self, certificate, areas):
        self.certificate, self.areas = certificate, areas  # {area id: login key}
        self.by_key = {key: area for area, key in areas.items()}
        self.lock = threading.Lock()
        self.users, self.votes = {}, {}
        self.logins = self.status_calls = 0
        self.version = "v1"
        self.fail_casts = 0
        handler = type("Handler", (Handler,), {"stack": self})
        self.server = ThreadingHTTPServer(("127.0.0.1", 0), handler)
        self.server.daemon_threads = True
        self.url = f"http://localhost:{self.server.server_port}"
        self.portal = "http://localhost:3000"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def close(self):
        self.server.shutdown()
        self.server.server_close()

    @property
    def login_url(self):
        return f"{self.portal}/tenant/{TENANT}/event/{EVENT}/login"

    def election(self, area):
        return ELECTIONS[sorted(self.areas).index(area) % len(ELECTIONS)]

    def realm_admin(self, path):
        table = "\n".join(f"{key},{area}" for area, key in self.areas.items())
        return {
            "": {"attributes": {"idp-lookup-table.areas": table}},
            f"/identity-provider/instances/{IDP}": {"config": {
                "signingCertificate": self.certificate, "idpEntityId": "https://idp.example.org", "entityId": REALM}},
            "/clients": [{"protocol": "saml", "attributes": {"saml_idp_initiated_sso_url_name": "vp-sso"}}],
            f"/identity-provider/instances/{IDP}/mappers": [{
                "name": "area", "identityProviderMapper": "sequent-attribute-lookup-idp-mapper",
                "config": {"lookup.table.name": "areas", "sources": "region##precinct", "separator": ":"}}],
        }.get(path)

    def files(self, area):
        election, style = self.election(area), f"style-{area}"
        urls = {name: f"{self.url}/files/{name}/{area}" for name in ("event_url", "election_url", "summary_url",
                                                                     "style_url")}
        return {"event_id": EVENT, "files": [{"id": style, "election_id": election, "version": self.version,
                                              "urls": urls}]}

    def document(self, name, area):
        ids = {"event_url": EVENT, "election_url": self.election(area)}
        contest = {"id": f"contest-{area}", "min_votes": 1, "max_votes": 1, "candidates": [{"id": "a"}, {"id": "b"}]}
        return {"id": ids.get(name, f"style-{area}"), "ballot_eml": {"area": area, "contests": [contest]}}

    def graphql(self, user, request):
        with self.lock:
            area = self.users[user]
            if "insert_cast_vote" not in request["query"]:
                self.status_calls += 1
                cast = [{"election_id": self.election(area)}] if user in self.votes else []
                return {"data": {"get_ballot_files_urls": self.files(area), "sequent_backend_cast_vote": cast}}
            if self.fail_casts:
                self.fail_casts -= 1
                return {"errors": [{"message": "unavailable", "extensions": {"code": "internal"}}]}
            if user in self.votes:
                return {"errors": [{"message": "already voted"}]}
            v = request["variables"]
            self.votes[user] = (area, json.loads(v["content"])["area"])
            return {"data": {"insert_cast_vote": {"ballot_id": v["ballotId"], "election_id": self.election(area),
                                                  "election_event_id": EVENT, "area_id": area}}}


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    disable_nagle_algorithm = True

    def log_message(self, *args):
        pass

    def reply(self, status, body=b"", headers=()):
        body = body if isinstance(body, bytes) else json.dumps(body).encode()
        self.send_response(status)
        for name, value in headers:
            self.send_header(name, value)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def user(self):
        return re.search(r"USER=([^;]+)", self.headers.get("Cookie", "")).group(1)

    def do_GET(self):
        path, _, query = self.path.partition("?")
        admin = f"/admin/realms/{REALM}"
        if path.startswith(admin):
            body = self.stack.realm_admin(path[len(admin):])
            self.reply(200 if body is not None else 404, body)
        elif path.startswith("/files/"):
            _, _, name, area = path.split("/")
            self.reply(200, self.stack.document(name, area))
        elif path == "/first-broker-login":
            self.sso_form()
        elif path.endswith("/auth"):
            q = dict(urllib.parse.parse_qsl(query))
            code = urllib.parse.quote(f"{self.user()}|{q['nonce']}")
            self.reply(302, headers=[("Location", f"{self.stack.login_url}#state={q['state']}&code={code}")])
        else:
            self.reply(404)

    def sso_form(self, headers=()):
        self.reply(200, b'<form method="post" action="/sso"><input name="SAMLResponse" value="x"/></form>', headers)

    def do_POST(self):
        body = self.rfile.read(int(self.headers["Content-Length"]))
        form = dict(urllib.parse.parse_qsl(body.decode())) if b"=" in body[:40] else {}
        if self.path == "/realms/master/protocol/openid-connect/token":
            self.reply(200 if form["password"] == "secret" else 401, {"access_token": jwt()})
        elif "/broker/" in self.path:
            self.broker(base64.b64decode(form["SAMLResponse"]).decode())
        elif self.path == "/sso":
            self.reply(302, headers=[("Location", self.stack.login_url)])
        elif self.path.endswith("/token"):
            user, nonce = form["code"].split("|")
            self.reply(200, {"access_token": jwt(preferred_username=user), "id_token": jwt(nonce=nonce)})
        elif self.path == "/v1/graphql":
            token = self.headers["Authorization"].split(".")[1]
            user = json.loads(base64.urlsafe_b64decode(token + "=="))["preferred_username"]
            self.reply(200, self.stack.graphql(user, json.loads(body)))
        else:
            self.reply(404)

    def broker(self, response):
        user = re.search(r"<saml:NameID[^>]*>([^@<]+)@", response).group(1)
        key = ":".join(re.findall(r"<saml:AttributeValue>([^<]+)<", response))
        with self.stack.lock:
            new = user not in self.stack.users
            self.stack.users[user] = self.stack.by_key[key]
            self.stack.logins += 1
        cookies = [("Set-Cookie", f"USER={user}; Path=/"), ("Set-Cookie", "AUTH_SESSION_ID=abc.keycloakx-0")]
        if new:
            self.reply(302, headers=[*cookies, ("Location", "/first-broker-login")])
        else:
            self.sso_form(cookies)
