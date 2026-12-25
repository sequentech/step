# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""One of the two servers with everything around it, and the notes that a flow makes."""

import json
import os
import re
import secrets
import subprocess
import time
from urllib.parse import quote, urlencode

from browser import CHALLENGE, VERIFIER, Admin, Browser, claims, request

OTHERS = "http://127.0.0.1:18210"
BOX = os.environ.get("E2E_BOX", "")
SERVERS = {
    "ironkeep": {"name": "ironkeep", "url": "http://127.0.0.1:18200", "others": "localhost", "queue": "e2e_queue_ironkeep"},
    "keycloak": {"name": "keycloak", "url": "http://127.0.0.1:18201", "others": BOX, "queue": "e2e_queue_keycloak"},
}
TENANT = "90505c8a-23a9-4cdf-a26b-4e19f6a097d5"
EVENT = "33f18502-a67c-4853-8333-a58630663559"
TENANT_REALM = f"tenant-{TENANT}"
EVENT_REALM = f"{TENANT_REALM}-event-{EVENT}"


class Notes:
    def __init__(self):
        self.seen, self.seconds = {}, 0

    def add(self, step, what, words=""):
        self.seen[step] = (what, words)

    def page(self, step, page):
        """What a page is: where it leads or what it asks for. Its wording is noted apart."""
        if page.gone:
            address, _, query = page.gone.partition("?")
            told = {k: v for k, v in page.query.items() if k in ("error", "error_description", "kc_action_status")}
            self.add(step, {"to": address.split("#")[0], "with": sorted(set(page.query) - {"iss"}), **told})
        else:
            fields = [f for f in page.fields() if f not in ("credentialId", "login", "cancel-aia")]
            self.add(step, {"status": page.status, "asks": fields, "complains": bool(page.errors)}, " / ".join(page.errors))
        return page


class Site:
    def __init__(self, server):
        self.server, self.url = server, server["url"]
        self.admin = Admin(self.url)
        self.others = server["others"]
        request("DELETE", f"{OTHERS}/_log")
        request("DELETE", f"{OTHERS}/_answer")
        self.prepare()

    def prepare(self):
        """What the realm files leave open: where mails go."""
        for realm in (TENANT_REALM, EVENT_REALM):
            rep = self.admin.call("GET", f"/admin/realms/{realm}").json()
            if not rep.get("smtpServer", {}).get("host"):
                rep["smtpServer"] = {"host": self.others, "port": "18211", "from": "e2e@example.org"}
                self.admin.call("PUT", f"/admin/realms/{realm}", rep)

    def realm(self, realm, **changes):
        """Changes settings; members of `attributes` one by one."""
        rep = self.admin.call("GET", f"/admin/realms/{realm}").json()
        rep.setdefault("attributes", {}).update(changes.pop("attributes", {}))
        rep.update(changes)
        self.admin.call("PUT", f"/admin/realms/{realm}", rep)

    def user(self, realm, password=None, groups=(), attributes=None, **rep):
        name = rep.pop("username", f"e2e-{secrets.token_hex(4)}")
        body = {"username": name, "enabled": True, "firstName": "Ann", "lastName": "Example",
                "attributes": attributes or {}, "groups": list(groups), **rep}
        if password:
            body["credentials"] = [{"type": "password", "value": password, "temporary": False}]
        made = self.admin.call("POST", f"/admin/realms/{realm}/users", body)
        return {"id": made.header("location").rsplit("/", 1)[1], "username": name, "password": password, **rep}

    def browser(self, **headers):
        return Browser(self.url, {k.replace("_", "-"): v for k, v in headers.items()})

    def begin(self, browser, realm, client, to, path="auth", **more):
        """Opens the login (or `registrations`) as an application does."""
        query = {"client_id": client, "redirect_uri": to, "response_type": "code", "scope": "openid", "state": "s",
                 "code_challenge": CHALLENGE, "code_challenge_method": "S256", **more}
        return browser.go(f"{self.url}/realms/{realm}/protocol/openid-connect/{path}?{urlencode(query)}")

    def tokens(self, realm, client, to, code):
        form = {"grant_type": "authorization_code", "client_id": client, "redirect_uri": to, "code": code,
                "code_verifier": VERIFIER}
        got = request("POST", f"{self.url}/realms/{realm}/protocol/openid-connect/token", urlencode(form),
                      {"Content-Type": "application/x-www-form-urlencoded"})
        return got.json()

    def claims(self, realm, client, to, page):
        """The claims for Hasura that a login ends with, without what is different each time."""
        got = self.tokens(realm, client, to, page.query.get("code", ""))
        if "access_token" not in got:
            return got
        return claims(got["access_token"])

    def got(self, kind=None, path=None, wait=5):
        """Requests and mails that arrived; waits for the first."""
        for _ in range(wait * 10 + 1):
            entries = request("GET", f"{OTHERS}/_log").json()["entries"]
            found = [e for e in entries if (not kind or e["kind"] == kind) and (not path or e.get("path") == path)]
            if found:
                return found
            time.sleep(0.1)
        return []

    def forget(self):
        request("DELETE", f"{OTHERS}/_log")

    def answer(self, path, status=200, body=None, **more):
        request("PUT", f"{OTHERS}/_answer", json.dumps({"path": path, "status": status, "body": body, **more}))

    def mail(self):
        return (self.got("mail") or [None])[-1]

    def text(self):
        """The last message to a phone."""
        sent = [e for e in self.got("http") if isinstance(e["body"], dict) and e["body"].get("Action") == "Publish"]
        return sent[-1]["body"] if sent else None

    def events(self, last=20):
        """The messages of the queue for the electoral log, decoded."""
        sql = f"select coalesce(json_agg(message order by msg_id), '[]') from (select * from pgmq.q_electoral_log_event_queue order by msg_id desc limit {last}) q"
        run = os.environ.get("E2E_RUN", f"docker exec -i {BOX}").split()
        out = subprocess.run([*run, "psql", "-qtA", "-h", "localhost", "-U", "ironkeep", "-d", self.server["queue"], "-c", sql],
                             capture_output=True, text=True, timeout=60, check=True)
        import base64

        return [json.loads(base64.b64decode(m["body"])) | {"_task": m["headers"]["task"]} for m in json.loads(out.stdout)]


def code_in(text):
    found = re.search(r"\b(\d{6})\b", text or "")
    return found[1] if found else None


def other_code(code):
    return "000000" if code != "000000" else "111111"
