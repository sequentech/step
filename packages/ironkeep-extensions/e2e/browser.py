# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""As much of a browser as a login needs, and the Admin API. Nothing but the standard library."""

import base64
import html
import http.client
import json
import re
from html.parser import HTMLParser
from urllib.parse import parse_qsl, urlencode, urljoin, urlsplit

VERIFIER = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"
CHALLENGE = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"


class Answer:
    def __init__(self, status, headers, body, url):
        self.status, self.headers, self.body, self.url = status, headers, body, url

    def header(self, name):
        return next((v for k, v in self.headers if k.lower() == name), None)

    def json(self):
        try:
            return json.loads(self.body)
        except ValueError:
            return None


def request(method, url, body=None, headers=None):
    parts = urlsplit(url)
    connection = http.client.HTTPConnection(parts.hostname, parts.port or 80, timeout=60)
    path = (parts.path or "/") + (f"?{parts.query}" if parts.query else "")
    connection.request(method, path, body, headers or {})
    answer = connection.getresponse()
    text = answer.read().decode("utf-8", "replace")
    connection.close()
    return Answer(answer.status, answer.getheaders(), text, url)


class Reader(HTMLParser):
    """Forms, and what a page says about mistakes."""

    ERRORS = re.compile(r"alert|feedback|input-error|error-text|invalid|message", re.I)
    HINTS = re.compile(r"help-message|instructions|(alert|pf-m)-(info|warning|success)", re.I)
    VOID = {"input", "br", "img", "meta", "link", "hr", "path", "source"}

    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.forms, self.links, self.errors, self.title, self.data = [], [], [], "", None
        self.form, self.stack, self.text = None, [], []

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        if tag == "form":
            self.form = {"id": a.get("id"), "action": a.get("action", ""), "fields": [], "buttons": []}
            self.forms.append(self.form)
        form = self.form or next((f for f in self.forms if f["id"] and f["id"] == a.get("form")), None)
        if form is not None and tag in ("input", "select", "textarea", "button"):
            field = {"name": a.get("name"), "type": a.get("type", tag), "value": a.get("value"),
                     "checked": "checked" in a, "required": "required" in a}
            button = tag == "button" or field["type"] in ("submit", "button", "image")
            form["buttons" if button else "fields"].append(field)
        if tag == "option" and form and form["fields"]:
            select = form["fields"][-1]
            select.setdefault("options", []).append(a.get("value"))
            if "selected" in a or select["value"] is None:
                select["value"] = a.get("value")
        if tag == "a" and a.get("href"):
            self.links.append(a["href"])
        if tag not in self.VOID:
            self.stack.append((tag, len(self.text), " ".join(filter(None, [a.get("class"), a.get("id"), a.get("role")]))))
            if tag == "script" and a.get("id") == "ik-page":
                self.data = len(self.text)

    def handle_endtag(self, tag):
        while self.stack:
            name, start, marks = self.stack.pop()
            said = " ".join("".join(self.text[start:]).split())
            if name == "title":
                self.title = said
            elif name == "script" and isinstance(self.data, int):
                self.data = json.loads("".join(self.text[start:]))
            elif name in ("div", "span", "p", "small") and self.ERRORS.search(marks) and said:
                if not any(self.HINTS.search(around) for around in (marks, *(m for _, _, m in self.stack))):
                    self.errors.append(said)
            if name in ("script", "style"):
                del self.text[start:]
            if name == tag:
                break
        if tag == "form":
            self.form = None

    def handle_data(self, data):
        self.text.append(data)


class Page:
    """What came back in the end: a page of the server, or the address of the application that it sent us to."""

    def __init__(self, answer, gone=None):
        self.answer, self.status, self.url, self.gone = answer, answer.status, answer.url, gone
        reader = Reader()
        if "html" in (answer.header("content-type") or ""):
            reader.feed(answer.body)
        self.forms, self.links, self.title = reader.forms, reader.links, reader.title
        self.text = " ".join("".join(reader.text).split())
        self.data = reader.data if isinstance(reader.data, dict) else None
        self.errors, self.kind = [], None
        if self.data:
            said = [m.get("text") for m in self.data.get("messages", []) if m.get("level") not in ("info", "success", "warning")]
            form = self.data.get("form") or {}
            said += [f.get("error") for f in form.get("fields", [])]
            self.errors = [html.unescape(re.sub(r"<[^>]*>", "", str(e))) for e in said if e]
            self.kind = self.data.get("kind")
        else:
            # The innermost element is the first that ends; those around it say the same with more
            for said in reader.errors:
                if not any(known in said for known in self.errors):
                    self.errors.append(said)
        action = re.search(r'"?loginAction"?\s*:\s*"([^"]+)"', answer.body)
        if action and not self.forms:  # a page that is drawn in the browser
            self.forms = [{"id": None, "action": action[1].encode().decode("unicode_escape").replace("\\/", "/"), "fields": [], "buttons": []}]
            self.kind = (re.search(r'"pageId"\s*:\s*"([^"]+)"', answer.body) or [None, None])[1]

    @property
    def query(self):
        parts = urlsplit(self.gone or self.url)
        return dict(parse_qsl(parts.query) + parse_qsl(parts.fragment))

    def fields(self):
        """The names of what a person can fill in or press."""
        names = {f["name"] for form in self.forms for f in form["fields"] + form["buttons"] if f["name"]}
        return sorted(names)

    def value(self, name):
        found = (f.get("value") for form in self.forms for f in form["fields"] if f["name"] == name)
        return next(found, None)


class Browser:
    def __init__(self, base, headers=None):
        self.base, self.headers, self.jar = base, headers or {}, {}

    def cookies(self, path):
        return "; ".join(f"{name}={value}" for (name, where), value in self.jar.items() if path.startswith(where))

    def go(self, url, form=None, method=None):
        """Follows redirects as long as they stay on the server."""
        method = method or ("GET" if form is None else "POST")
        for _ in range(20):
            headers = {"Accept": "text/html,*/*", "Accept-Language": "en", "User-Agent": "e2e", **self.headers}
            if cookies := self.cookies(urlsplit(url).path):
                headers["Cookie"] = cookies
            body = None
            if form is not None:
                body, headers["Content-Type"] = urlencode(form), "application/x-www-form-urlencoded"
                headers["Origin"] = self.base
            answer = request(method, url, body, headers)
            for name, value in answer.headers:
                if name.lower() == "set-cookie":
                    self.keep(value)
            to = answer.header("location")
            if answer.status not in (301, 302, 303, 307, 308) or not to:
                return Page(answer)
            to = urljoin(url, to)
            if not to.startswith(self.base + "/"):
                return Page(answer, gone=to)
            if answer.status not in (307, 308):
                method, form = "GET", None
            url = to
        raise RuntimeError(f"too many redirects at {url}")

    def keep(self, line):
        first, *rest = [part.strip() for part in line.split(";")]
        name, _, value = first.partition("=")
        marks = {k.strip().lower(): v for k, _, v in (part.partition("=") for part in rest)}
        key = (name, marks.get("path", "/"))
        if marks.get("max-age") == "0" or "1970" in marks.get("expires", ""):
            self.jar.pop(key, None)
        else:
            self.jar[key] = value

    def submit(self, page, values, button=None, form=None):
        """Sends a form of the page as a browser would, with what is in it already."""
        wanted = set(values) | ({button} if button else set())
        fitting = [f for f in page.forms if wanted & {x["name"] for x in f["fields"] + f["buttons"]}]
        form = form or (fitting or page.forms or [None])[0]
        if form is None:
            raise RuntimeError(f"no form at {page.url} ({page.status}): {page.text[:300]}")
        data = {}
        for field in form["fields"]:
            if field["name"] and (field["type"] not in ("checkbox", "radio") or field["checked"]):
                data[field["name"]] = field["value"] or ""
        for field in form["buttons"]:
            if button and field["name"] == button:
                data[button] = field["value"] or ""
        data.update(values)
        return self.go(urljoin(page.url, form["action"] or page.url), data)


def claims(token):
    part = token.split(".")[1]
    return json.loads(base64.urlsafe_b64decode(part + "=" * (-len(part) % 4)))


class Admin:
    """The Admin API, as the administrator of the first realm."""

    def __init__(self, base):
        self.base, self.token = base, None

    def call(self, method, path, body=None, expect=(200, 201, 204)):
        for again in (False, True):
            if again or not self.token:
                form = {"grant_type": "password", "client_id": "admin-cli", "username": "admin", "password": "admin"}
                got = request("POST", f"{self.base}/realms/master/protocol/openid-connect/token", urlencode(form),
                              {"Content-Type": "application/x-www-form-urlencoded"})
                self.token = got.json()["access_token"]
            data = None if body is None else json.dumps(body)
            answer = request(method, f"{self.base}{path}", data,
                             {"Authorization": f"Bearer {self.token}", "Content-Type": "application/json"})
            if answer.status != 401:
                break
        if expect and answer.status not in expect:
            raise RuntimeError(f"{method} {path}: {answer.status} {answer.body[:500]}")
        return answer
