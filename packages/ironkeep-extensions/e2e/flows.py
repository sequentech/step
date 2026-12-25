# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""What people and services do, one function each. `see` takes notes; the same steps run on both servers."""

import re

from site_under_test import EVENT_REALM, TENANT, TENANT_REALM, code_in, other_code

ADMIN_APP = ("admin-portal", "http://localhost:3002/")
VOTER_APP = ("voting-portal", "http://127.0.0.1:3000/")
PASSWORD = "Correct-Horse-7"
PHONE = "sequent.read-only.mobile-number"
AREA = "bbbbbbbb-0000-4000-8000-000000000001"


def hasura(claims):
    """The part of a token that Hasura and the portals read."""
    if "sub" not in claims:
        return claims
    told = {k: v for k, v in claims.items() if k.startswith("https://") or k in ("acr", "azp", "scope", "typ", "trustee")}
    told = {k: dict(v) if isinstance(v, dict) else v for k, v in told.items()}
    for part in told.values():
        if isinstance(part, dict):
            for name, value in part.items():
                part[name] = "SUB" if value == claims["sub"] else sorted(value) if isinstance(value, list) else value
    if "scope" in told:
        told["scope"] = " ".join(sorted(told["scope"].split()))
    return told


def admin_user(site, **more):
    return site.user(TENANT_REALM, PASSWORD, groups=["/admin"], attributes={"tenant-id": [TENANT], **more.pop("attributes", {})}, **more)


def voter(site, **more):
    attributes = {"tenant-id": [TENANT], "area-id": [AREA], **more.pop("attributes", {})}
    return site.user(EVENT_REALM, PASSWORD, groups=["/voter"], attributes=attributes, **more)


def sign_in(site, browser, page, user, password=None):
    return browser.submit(page, {"username": user["username"], "password": password or user["password"]})


def code_field(page):
    """The field for a code: with our modules one of the names of the Java pages."""
    return next((f for f in ("code", "otp", "message-otp") if f in page.fields()), "code")


def flow_admin_login_email_and_mobile(site, see):
    user = admin_user(site, email="ann-{}@example.org".format(id(site)), attributes={PHONE: ["+34600000001"]})
    browser = site.browser()
    page = see.page("login page", site.begin(browser, TENANT_REALM, *ADMIN_APP))
    page = see.page("right password", sign_in(site, browser, page, user))
    mail = site.mail()
    see.add("mail", {"code": bool(code_in(mail and mail["text"])), "html": bool(mail and mail["html"])}, mail and mail["subject"])
    code = code_in(mail["text"])
    page = see.page("wrong code", browser.submit(page, {code_field(page): other_code(code)}))
    site.forget()
    page = see.page("right code", browser.submit(page, {code_field(page): code}))
    text = site.text()
    see.add("text to the phone", {k: v for k, v in (text or {}).items() if k != "Message"}, re.sub(r"\d{6}", "CODE", (text or {}).get("Message", "")))
    page = see.page("wrong code of the phone", browser.submit(page, {code_field(page): "12"}))
    page = see.page("right code of the phone", browser.submit(page, {code_field(page): code_in(text["Message"])}))
    see.add("claims", hasura(site.claims(TENANT_REALM, *ADMIN_APP, page)))


def flow_voter_login_password(site, see):
    user = voter(site, attributes={"authorized-election-ids": ["election-1"]})
    browser = site.browser()
    page = see.page("login page", site.begin(browser, EVENT_REALM, *VOTER_APP))
    page = see.page("wrong password", sign_in(site, browser, page, user, "wrong"))
    page = see.page("right password", sign_in(site, browser, page, user))
    see.add("claims", hasura(site.claims(EVENT_REALM, *VOTER_APP, page)))
    see.add("asked Hasura", sorted({e["path"] for e in site.got("http", wait=1)}))
