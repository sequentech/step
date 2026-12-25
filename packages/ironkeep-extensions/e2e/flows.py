# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""What people and services do, one function each. `see` takes notes; the same steps run on both servers."""

import base64
import html
import json
import re
import secrets
import subprocess
import tempfile
import time
import uuid
from datetime import datetime, timedelta, timezone
from urllib.parse import parse_qsl, quote, urlencode

from browser import claims, request
from site_under_test import EVENT, EVENT_REALM, TENANT, TENANT_REALM, code_in, other_code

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


def new_number():
    """A number that no account has yet: so many can have the same one, and the databases stay."""
    return f"+346{secrets.randbelow(10**8):08}"


def goes_on(see, step, browser, page):
    """Presses the button of a page that only asks whether to continue here."""
    asks = not page.gone and bool(page.forms) and not page.forms[0]["fields"] and page.status == 200
    see.add(f"{step}: asks whether to continue", asks)
    return see.page(step, browser.submit(page, {}) if asks else page)


def flow_admin_login_email_and_mobile(site, see):
    number = new_number()
    user = admin_user(site, email=f"{site.unique()}@example.org", attributes={PHONE: [number]})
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
    told = {k: "THE NUMBER" if v == number else v for k, v in (text or {}).items() if k != "Message"}
    see.add("text to the phone", told, re.sub(r"\d{6}", "CODE", (text or {}).get("Message", "")))
    time.sleep(1.1)  # two wrong codes in one second may lock the account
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


CHANNEL = "sequent.read-only.message-channel"
NUMBER = "sequent.read-only.message-number"


def says(text):
    """A message without its codes, links and names."""
    text = re.sub(r"https?://\S+", "LINK", text or "")
    return " ".join(re.sub(r"e2e-\w+", "NAME", re.sub(r"\d{6}", "CODE", text)).split())


def flow_voter_login_code_by_mail(site, see):
    user = voter(site, email=f"{site.unique()}@example.org", attributes={CHANNEL: ["EMAIL"]})
    browser = site.browser()
    page = sign_in(site, browser, site.begin(browser, EVENT_REALM, *VOTER_APP), user)
    see.page("asks for the code", page)
    mail = site.mail()
    see.add("mail", bool(mail), f"{mail and mail['subject']}: {says(mail and mail['text'])}")
    page = see.page("again at once", browser.submit(page, {}, button="resend"))
    see.add("mails", len(site.got("mail")))
    page = see.page("right code", browser.submit(page, {"code": code_in(site.mail()["text"])}))
    see.add("claims", hasura(site.claims(EVENT_REALM, *VOTER_APP, page)))


def flow_voter_login_code_by_text(site, see):
    user = voter(site, attributes={CHANNEL: ["SMS"], NUMBER: [new_number()]})
    browser = site.browser()
    page = see.page("asks for the code", sign_in(site, browser, site.begin(browser, EVENT_REALM, *VOTER_APP), user))
    text = site.text()
    see.add("text", bool(text), says(text and text["Message"]))
    code = code_in(text["Message"])
    for attempt in range(1, 6):
        page = see.page(f"wrong code {attempt}", browser.submit(page, {"code": other_code(code)}))
        if "code" not in page.fields():
            break
    if "code" in page.fields():
        see.page("right code too late", browser.submit(page, {"code": code}))


def flow_code_expires_and_resend(site, see):
    settings = {"messageCourierAttribute": "EMAIL", "ttl": "2", "length": "6", "resendCoudActivationTimer": "1",
                "code-page-disclosure": "NAMED", "deferredUserAttribute": "false"}
    flow = site.flow(EVENT_REALM, "e2e short code", [("auth-username-password-form", {}), ("message-otp-authenticator", settings)])
    app = site.client(EVENT_REALM, "e2e-short-code", flow)
    user = voter(site, email=f"{site.unique()}@example.org")
    browser = site.browser()
    page = see.page("asks for the code", sign_in(site, browser, site.begin(browser, EVENT_REALM, *app), user))
    first = code_in(site.mail()["text"])
    time.sleep(3)
    page = see.page("expired code", browser.submit(page, {"code": first}))
    site.forget()
    page = see.page("send again", browser.submit(page, {}, button="resend"))
    mail = site.mail()
    see.add("new mail", bool(mail))
    page = see.page("first code after the second", browser.submit(page, {"code": first}))
    see.page("second code", browser.submit(page, {"code": code_in(mail["text"])}))


def flow_forgotten_password(site, see):
    site.realm(EVENT_REALM, resetPasswordAllowed=True)
    user = voter(site, email=f"{site.unique()}@example.org")
    browser = site.browser()
    page = site.begin(browser, EVENT_REALM, *VOTER_APP)
    see.add("link on the login page", any("reset-credentials" in x for x in page.links + found_links(page)))
    page = see.page("who are you", browser.go(reset_link(site, page)))
    away = see.page("a wrong address", browser.submit(page, {"username": user["username"], "email": "other@example.org"}))
    see.add("mails to nobody", len(site.got("mail", wait=1)))
    browser = site.browser()
    page = site.begin(browser, EVENT_REALM, *VOTER_APP)
    page = browser.go(reset_link(site, page))
    page = see.page("the right address", browser.submit(page, {"username": user["username"], "email": user["email"]}))
    see.add("the same page for both", page.text == away.text)
    mail = site.mail()
    if not mail:
        return see.add("mail", False)
    see.add("mail", bool(mail), f"{mail['subject']}: {re.sub('[^ ]*[0-9][^ ]*', 'X', says(mail['text']))}")
    now = site.look(EVENT_REALM, user)
    see.add("noted on the voter", sorted(now.get("attributes", {})) + now.get("requiredActions", []))
    new = re.findall(r"password is (\S+)\. ", mail["text"])
    see.add("passwords in the mail", len(new))
    browser = site.browser()
    page = see.page("the new password", sign_in(site, browser, site.begin(browser, EVENT_REALM, *VOTER_APP), user, (new or [""])[0]))
    if "password-new" in page.fields():
        see.page("a password of one's own", browser.submit(page, {"password-new": "Another-Horse-8", "password-confirm": "Another-Horse-8"}))
    # The last one, because after a wrong password not even the right one is taken for a while
    browser = site.browser()
    page = site.begin(browser, EVENT_REALM, *VOTER_APP)
    see.page("the old password", sign_in(site, browser, page, user))


def found_links(page):
    """Links that a page of Ironkeep gives as data."""
    return re.findall(r"(?:https?:)?/[^\"'\s<>\\]+", page.answer.body.replace("&amp;", "&").replace("\\u0026", "&"))


def flow_reset_by_code(site, see):
    code = {"messageCourierAttribute": "CHOSEN", "ttl": "300", "length": "6", "deferredUserAttribute": "false"}
    flow = site.flow(EVENT_REALM, "e2e reset by code", [
        ("reset-credentials-choose-user", {}), ("message-otp-authenticator", code), ("reset-password", {}), ("reset-message-otp", {})])
    before = site.admin.call("GET", f"/admin/realms/{EVENT_REALM}").json()["resetCredentialsFlow"]
    site.realm(EVENT_REALM, resetPasswordAllowed=True, resetCredentialsFlow=flow)
    try:
        user = voter(site, email=f"{site.unique()}@example.org", attributes={CHANNEL: ["EMAIL"]})
        browser = site.browser()
        page = site.begin(browser, EVENT_REALM, *VOTER_APP)
        page = see.page("who are you", browser.go(reset_link(site, page)))
        page = see.page("asks for the code", browser.submit(page, {"username": user["username"]}))
        mail = site.mail()
        see.add("mail", bool(mail), says(mail and mail["text"]))
        code = code_in(mail["text"])
        page = see.page("wrong code", browser.submit(page, {code_field(page): other_code(code)}))
        page = see.page("right code", browser.submit(page, {code_field(page): code}))
        page = see.page("new password", browser.submit(page, {"password-new": "Another-Horse-8", "password-confirm": "Another-Horse-8"}))
        browser = site.browser()
        see.page("signs in with it", sign_in(site, browser, site.begin(browser, EVENT_REALM, *VOTER_APP), user, "Another-Horse-8"))
        browser = site.browser()
        page = browser.go(reset_link(site, site.begin(browser, EVENT_REALM, *VOTER_APP)))
        see.page("somebody who does not exist", browser.submit(page, {"username": "nobody-here"}))
    finally:
        site.realm(EVENT_REALM, resetCredentialsFlow=before)


def reset_link(site, page):
    return site.absolute(page, next(x for x in page.links + found_links(page) if "reset-credentials" in x))


POST = "embassy"


def windows():
    now = datetime.now(timezone.utc)
    say = lambda days: (now + timedelta(days=days)).strftime("%Y-%m-%dT00:00:00Z")
    return {name: {"election_id": f"election-{name}", "opens_at": say(a), "closes_at": say(b), "time_zone": "Europe/Madrid"}
            for name, a, b in (("Open", -2, 2), ("Later", 2, 4), ("Past", -4, -2))} | {"Broken": {"election_id": "x"}}


def person(site, **more):
    name = site.unique()
    return {"username": name, "email": f"{name}@example.org", "firstName": "Ann", "lastName": "Example",
            "password": PASSWORD, "password-confirm": PASSWORD, **more}


def flow_registration_with_window(site, see):
    site.realm(EVENT_REALM, attributes={"enrollment_windows": json.dumps(windows())})
    site.profile(EVENT_REALM, POST)
    browser = site.browser()
    page = see.page("form", site.begin(browser, EVENT_REALM, *VOTER_APP, path="registrations"))
    for post in ("Later", "Past", "Broken"):
        page = see.page(f"window {post}", browser.submit(page, person(site, **{POST: post})))
    page = see.page("passwords differ", browser.submit(page, person(site, **{POST: "Open", "password-confirm": "x"})))
    who = person(site, **{POST: "Open"})
    page = see.page("window Open", browser.submit(page, who))
    found = site.admin.call("GET", f"/admin/realms/{EVENT_REALM}/users?username={who['username']}&exact=true").json()
    see.add("the new user", [{k: u.get(k) for k in ("enabled", "emailVerified", "firstName", "requiredActions", "attributes")} for u in found])


def enrolment(site, see, decision, status=200, choice="REJECT"):
    """Registers with the deferred creation: the census decides."""
    names = "firstName,lastName,embassy,dateOfBirth"
    lookup = {"search-attributes": names, "update-attributes": "email,sequent.read-only.mobile-number", "auto-login": "false",
              "unset-attributes": "sequent.read-only.id-card-number-validated", "auto-2fa": "true", "messageCourierAttribute": "EMAIL",
              "telUserAttribute": PHONE, "no-matching-voter-policy": choice, "reply-by-hours": "72"}
    code = {"messageCourierAttribute": "EMAIL", "deferredUserAttribute": "true", "ttl": "300", "length": "6", "telUserAttribute": PHONE,
            "code-progress-policy": "SHOW"}
    flow = site.flow(EVENT_REALM, "e2e enrolment", [
        ({"form": [("enrollment-window-check", {}), ("deferred-registration-user-creation", {"user-status": "sequent.read-only.id-card-number-validated"})]}, {}),
        ("message-otp-authenticator", code),
        ("lookup-and-update-user", lookup),
    ])
    site.profile(EVENT_REALM, POST, "dateOfBirth", PHONE, "sequent.read-only.id-card-number-validated")
    realm = site.admin.call("GET", f"/admin/realms/{EVENT_REALM}").json()
    site.realm(EVENT_REALM, registrationFlow=flow, registrationEmailAsUsername=False, attributes={"enrollment_windows": json.dumps(windows())})
    try:
        registered = voter(site, firstName="Eve", lastName="Listed")
        nothing = {"user_id": None, "application_id": "3f0c1c52-0000-4000-8000-000000000001", "application_type": "AUTOMATIC", "mismatches": None,
                   "fields_match": None, "attributes_unset": None, "rejection_reason": None, "rejection_message": None}
        answer = {**nothing, **decision}
        if answer["user_id"] == "THE VOTER":
            answer["user_id"] = registered["id"]
        site.answer("/verify-application", status, answer)
        browser = site.browser()
        page = see.page("form", site.begin(browser, EVENT_REALM, *VOTER_APP, path="registrations"))
        who = person(site, **{POST: "Open", "dateOfBirth": "1980-02-03", "firstName": "Eve", "lastName": "Listed"})
        del who["username"]  # hidden in the form
        page = see.page("sent", browser.submit(page, who))
        mail = site.mail()
        see.add("mail with the code", bool(mail and code_in(mail["text"])), says(mail and mail["text"]))
        site.forget()
        page = see.page("decided", browser.submit(page, {code_field(page): code_in(mail["text"])}))
        see.add("text of the page", bool(page.text), page.text[:600])
        asked = site.got("http", "/verify-application", wait=1)
        body = asked[0]["body"] if asked else {}
        for name in ("applicant_data", "annotations", "labels"):
            if isinstance(body.get(name), str):
                body[name] = json.loads(body[name])
        see.add("asked the census", shape(body, who))
        see.add("token of the question", bool(asked and "authorization" in asked[0]["headers"]))
        mail = site.got("mail", wait=2)
        see.add("mail about it", len(mail), says(mail[-1]["subject"] + ": " + mail[-1]["text"]) if mail else "")
        now = site.look(EVENT_REALM, registered)
        see.add("the voter afterwards", {"email": now.get("email") == who["email"], "verified": now.get("emailVerified"),
                                         "attributes": sorted(now.get("attributes", {})), "actions": now.get("requiredActions")})
        kinds = site.admin.call("GET", f"/admin/realms/{EVENT_REALM}/users/{registered['id']}/credentials").json()
        see.add("credentials", sorted(c["type"] for c in kinds))
        if decision["application_status"] == "ACCEPTED":
            browser = site.browser()
            see.page("signs in", sign_in(site, browser, site.begin(browser, EVENT_REALM, *VOTER_APP), registered | {"password": who["password"]}))
    finally:
        site.realm(EVENT_REALM, **{k: realm[k] for k in ("registrationFlow", "registrationEmailAsUsername")})


def shape(value, known):
    """What is sent, with what is new each time replaced by what it is."""
    names = {v: k.upper() for k, v in known.items() if k in ("username", "email", "password")}
    if isinstance(value, dict):
        return {k: shape(v, known) for k, v in sorted(value.items())}
    if isinstance(value, list):
        return [shape(v, known) for v in value]
    if isinstance(value, str):
        if value in names:
            return names[value]
        if value[:1] in "[{" and value[-1:] in "]}":
            try:
                return shape(json.loads(value), known)
            except ValueError:
                pass
        if value not in (TENANT, EVENT) and re.fullmatch(r"[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}", value):
            return "ID"
        if re.fullmatch(r"(?=.*[0-9])(?=.*[A-Z])[\w+/=-]{20,}", value):
            return "RANDOM"
        return re.sub(r"(?<=^users/)[0-9a-f-]{36}", "ID", value)
    if isinstance(value, int) and value > 10**9:
        return "TIME"
    return value


def flow_enrolment_approved(site, see):
    enrolment(site, see, {"application_status": "ACCEPTED", "user_id": "THE VOTER"})


def flow_enrolment_pending(site, see):
    enrolment(site, see, {"application_status": "PENDING", "application_type": "MANUAL", "mismatches": "1", "rejection_reason": "INSUFFICIENT_INFORMATION",
                          "fields_match": {"firstName": True, "dateOfBirth": False}})


def flow_enrolment_rejected(site, see):
    enrolment(site, see, {"application_status": "REJECTED", "rejection_reason": "NO_VOTER", "mismatches": "2",
                          "fields_match": {"firstName": False, "dateOfBirth": False}})


def flow_enrolment_already_approved(site, see):
    enrolment(site, see, {"application_status": "REJECTED", "rejection_reason": "ALREADY_APPROVED"})


def flow_enrolment_census_fails(site, see):
    enrolment(site, see, {"application_status": "REJECTED", "message": "no"}, status=500)


def flow_required_actions(site, see):
    """Set up a second factor by mail and by phone, a channel for messages and a new password, as an application asks for it."""
    user = admin_user(site)
    browser = site.browser()
    page = see.page("signs in without a second factor", sign_in(site, browser, site.begin(browser, TENANT_REALM, *ADMIN_APP), user))
    for action, contact in (("email-otp-ra", f"{site.unique()}@example.org"), ("mobile-otp-ra", new_number())):
        site.forget()
        if "requiredActionName" in page.fields():
            page = see.page("chooses mail", browser.submit(page, {"requiredActionName": action}))
        else:
            page = see.page(f"{action}: page", site.begin(browser, TENANT_REALM, *ADMIN_APP, kc_action=action))
        if page.gone:
            continue
        page = see.page(f"{action}: nothing entered", browser.submit(page, {"contact": ""}))
        page = see.page(f"{action}: contact", browser.submit(page, {"contact": contact}))
        code = code_in((site.mail() or {}).get("text") if "mail" in action else (site.text() or {}).get("Message"))
        see.add(f"{action}: a code came", bool(code))
        page = see.page(f"{action}: wrong code", browser.submit(page, {code_field(page): other_code(code)}))
        page = see.page(f"{action}: right code", browser.submit(page, {code_field(page): code}))
    now = site.look(TENANT_REALM, user)
    see.add("the user afterwards", {"email": bool(now.get("email")), "verified": now.get("emailVerified"), "attributes": sorted(now.get("attributes", {}))})
    kinds = site.admin.call("GET", f"/admin/realms/{TENANT_REALM}/users/{user['id']}/credentials").json()
    see.add("credentials", sorted(c["type"] for c in kinds))


def flow_required_action_mfa_selector(site, see):
    user = admin_user(site, requiredActions=["mfa-method-selector"])
    browser = site.browser()
    page = see.page("asks for the method", sign_in(site, browser, site.begin(browser, TENANT_REALM, *ADMIN_APP), user))
    see.add("methods", [f.get("value") for form in page.forms for f in form["fields"] + form["buttons"]], page.text[:300])


def flow_message_channel_change(site, see):
    """A voter moves to codes by text. It is offered while every code step of the realm sends to the voter's own channel."""
    channels = [{"channel": "EMAIL", "purposes": ["OTP", "NOTICE"]}, {"channel": "SMS", "purposes": ["OTP"]}]
    others = fixed_code_steps(site, EVENT_REALM)
    for path, step in others:
        site.admin.call("PUT", path, {**step, "requirement": "DISABLED"}, expect=(200, 202, 204))
    site.realm(EVENT_REALM, attributes={"sequent.messaging": json.dumps({"version": 1, "channels": channels})})
    try:
        got = request("GET", f"{site.url}/realms/{EVENT_REALM}/messaging-channels")
        see.add("offered to all", {"status": got.status, "body": got.json()})
        user = voter(site, email=f"{site.unique()}@example.org")
        browser = site.browser()
        page = see.page("signs in", sign_in(site, browser, site.begin(browser, EVENT_REALM, *VOTER_APP), user))
        page = site.begin(browser, EVENT_REALM, *VOTER_APP, kc_action="message-channel-ra")
        again = "password" in page.fields()
        see.add("asks for the password once more", again)
        if again:
            page = browser.submit(page, {"password": PASSWORD})
        see.page("where to", page)
        if page.gone:
            return
        form = {"channel": "SMS", "contact": new_number()}
        page = see.page("without consent", browser.submit(page, form))
        page = see.page("with consent", browser.submit(page, {**form, "sequent.message-consent": "1:SMS"}))
        text = site.text()
        see.add("a code by text", bool(text), says(text and text["Message"]))
        code = code_in(text and text["Message"])
        page = see.page("wrong code", browser.submit(page, {code_field(page): other_code(code)}))
        see.page("right code", browser.submit(page, {code_field(page): code}))
        now = site.look(EVENT_REALM, user).get("attributes", {})
        see.add("noted on the voter", {"names": sorted(now), "channel": now.get(CHANNEL), "number": now.get(NUMBER) == [form["contact"]]})
    finally:
        site.realm(EVENT_REALM, attributes={"sequent.messaging": ""})
        for path, step in others:
            site.admin.call("PUT", path, step, expect=(200, 202, 204))


def fixed_code_steps(site, realm):
    """The code steps in flows of these tests, whose settings say how to send."""
    root = f"/admin/realms/{realm}/authentication/flows"
    paths = [f"{root}/{quote(f['alias'])}/executions" for f in site.admin.call("GET", root).json() if f["alias"].startswith("e2e ")]
    return [(path, step) for path in paths for step in site.admin.call("GET", path).json()
            if step.get("providerId") == "message-otp-authenticator" and step["requirement"] != "DISABLED"]


def flow_messaging_channels(site, see):
    for realm, name in ((TENANT_REALM, "tenant"), (EVENT_REALM, "event")):
        got = request("GET", f"{site.url}/realms/{realm}/messaging-channels", headers={"Origin": "http://127.0.0.1:3000"})
        see.add(name, {"status": got.status, "body": got.json(), "cors": got.header("access-control-allow-origin"), "cache": got.header("cache-control")})


def flow_smart_link(site, see):
    flow = site.flow(TENANT_REALM, "e2e smart link", [("smart-link", {})])
    app = site.client(TENANT_REALM, "e2e-smart-link", flow)
    user = admin_user(site, email=f"{site.unique()}@example.org")
    browser = site.browser()
    page = see.page("who are you", site.begin(browser, TENANT_REALM, *app))
    see.page("nobody", browser.submit(page, {"username": "nobody@example.org"}))
    see.add("mails to nobody", len(site.got("mail", wait=1)))
    browser = site.browser()
    page = site.begin(browser, TENANT_REALM, *app)
    page = see.page("sent", browser.submit(page, {"username": user["email"]}))
    mail = site.mail()
    see.add("mail", bool(mail), f"{mail and mail['subject']}: {says(mail and mail['text'])}")
    link = re.search(r"https?://\S+action-token\S+", mail["text"])[0]
    other = site.browser()
    page = goes_on(see, "link in another browser", other, other.go(link))
    see.add("claims", {k: v for k, v in hasura(site.claims(TENANT_REALM, *app, page)).items() if k in ("acr", "azp", "scope", "error")})
    another = site.browser()
    goes_on(see, "link a second time", another, another.go(link))
    see.page("link that was changed", site.browser().go(link.replace("key=ey", "key=ex")))
    see.add("mail is verified", site.look(TENANT_REALM, user).get("emailVerified"))


def flow_one_time_link(site, see):
    settings = {"messageCourierAttribute": "EMAIL", "ttl": "300", "length": "6", "one-time-link": "true", "deferredUserAttribute": "false",
                "code-page-disclosure": "NAMED", "resendCoudActivationTimer": "1"}
    flow = site.flow(EVENT_REALM, "e2e one-time link", [("auth-username-password-form", {}), ("message-otp-authenticator", settings)])
    app = site.client(EVENT_REALM, "e2e-one-time-link", flow)
    user = voter(site, email=f"{site.unique()}@example.org")
    browser = site.browser()
    page = see.page("waits for the link", sign_in(site, browser, site.begin(browser, EVENT_REALM, *app), user))
    mail = site.mail()
    see.add("mail", bool(mail), says(mail and mail["text"]))
    link = re.search(r"https?://\S+action-token\S+", mail["text"])[0]
    page = see.page("link in the same browser", browser.go(link))
    see.page("link a second time", site.browser().go(link))
    browser = site.browser()
    site.forget()
    sign_in(site, browser, site.begin(browser, EVENT_REALM, *app), user)
    link = re.search(r"https?://\S+action-token\S+", site.mail()["text"])[0]
    other = site.browser()
    goes_on(see, "link in another browser", other, other.go(link))


def service(site, realm, *roles, client=None):
    """The token of a service with these roles of the realm (or of a client)."""
    name = "e2e-service-" + "-".join(roles)[:40]
    site.client(realm, name, publicClient=False, secret="e2e", serviceAccountsEnabled=True, standardFlowEnabled=False)
    root = f"/admin/realms/{realm}"
    of = lambda who: site.admin.call("GET", f"{root}/clients?clientId={who}").json()[0]["id"]
    user = site.admin.call("GET", f"{root}/clients/{of(name)}/service-account-user").json()
    for role in roles:
        at = f"{root}/clients/{of(client)}/roles" if client else f"{root}/roles"
        if client is None and site.admin.call("GET", f"{at}/{role}", expect=()).status == 404:
            site.admin.call("POST", at, {"name": role})
        found = site.admin.call("GET", f"{at}/{role}").json()
        where = f"clients/{of(client)}" if client else "realm"
        site.admin.call("POST", f"{root}/users/{user['id']}/role-mappings/{where}", [found])
    form = urlencode({"grant_type": "client_credentials", "client_id": name, "client_secret": "e2e"})
    got = request("POST", f"{site.url}/realms/{realm}/protocol/openid-connect/token", form, {"Content-Type": "application/x-www-form-urlencoded"})
    return got.json()["access_token"]


def flow_ivr_config(site, see):
    path = f"{site.url}/realms/{EVENT_REALM}/ivr-config"
    ask = lambda token=None: request("GET", path, headers={"Authorization": f"Bearer {token}"} if token else {})
    got = ask()
    see.add("without a token", {"status": got.status}, got.body[:200])
    got = ask("no.token.this")
    see.add("with a bad token", {"status": got.status}, got.body[:200])
    got = ask(service(site, EVENT_REALM, "offline_access"))
    see.add("without the role", {"status": got.status}, got.body[:200])
    got = ask(service(site, EVENT_REALM, "ivr-config-read"))
    see.add("with the role", {"status": got.status, "body": got.json()}, got.body[:300])


def flow_manual_verification(site, see):
    path = f"{site.url}/realms/{EVENT_REALM}/manual-verification"
    got = request("GET", f"{path}/ping")
    see.add("ping", {"status": got.status, "body": got.json()})
    user = voter(site)
    ask = lambda token, **q: request("GET", f"{path}/generate-link?{urlencode({'userId': user['id'], 'redirectUri': VOTER_APP[1], **q})}",
                                     headers={"X-Sequent-Verification-Initiation": "11111111-0000-4000-8000-000000000001",
                                              "X-Sequent-Verification-Proof": "22222222-0000-4000-8000-000000000002", **({"Authorization": f"Bearer {token}"} if token else {})})
    got = ask(None)
    see.add("without a token", {"status": got.status}, got.body[:200])
    got = ask(service(site, EVENT_REALM, "offline_access"))
    see.add("without the role", {"status": got.status}, got.body[:200])
    token = service(site, EVENT_REALM, "manage-users", client="realm-management")
    got = ask(token, redirectUri="https://elsewhere.example.org/")
    see.add("to a foreign address", {"status": got.status}, got.body[:200])
    got = ask(token, userId="00000000-0000-4000-8000-000000000000")
    see.add("of nobody", {"status": got.status}, got.body[:200])
    site.answer("/manual-verification-authority", 403)
    got = ask(token)
    see.add("refused by the authority", {"status": got.status}, got.body[:200])
    site.answer("/manual-verification-authority", 204)
    site.forget()
    got = ask(token)
    see.add("allowed", {"status": got.status, "with": sorted(got.json() or {})}, "" if got.status == 200 else got.body[:300])
    asked = site.got("http", "/manual-verification-authority", wait=1)
    see.add("asked the authority", [shape(e["body"], {"user": user["id"]}) for e in asked])
    if got.status == 200:
        page = see.page("the voter opens it", site.browser().go(got.json()["link"]))
        see.add("text", bool(page.text), page.text[:300])
        see.page("a second time", site.browser().go(got.json()["link"]))


def certificate(issuer, subject):
    """A certificate for the voter, signed by an authority of that name."""
    with tempfile.TemporaryDirectory() as box:
        run = lambda *line: subprocess.run(["openssl", *line], cwd=box, check=True, capture_output=True)
        with open(f"{box}/v.ext", "w") as told:
            told.write("basicConstraints=CA:FALSE\nkeyUsage=digitalSignature\nextendedKeyUsage=clientAuth\n")
        run("req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256", "-nodes", "-keyout", "ca.key", "-out", "ca.pem", "-days", "2", "-subj", f"/CN={issuer}")
        run("req", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256", "-nodes", "-keyout", "v.key", "-out", "v.csr", "-subj", subject)
        run("x509", "-req", "-in", "v.csr", "-CA", "ca.pem", "-CAkey", "ca.key", "-CAcreateserial", "-days", "2", "-extfile", "v.ext", "-out", "v.pem")
        return tuple(open(f"{box}/{name}").read() for name in ("ca.pem", "v.pem"))


def flow_certificate_login(site, see):
    app = ("voting-portal-certs", "http://127.0.0.1:8090/")
    _, own = certificate("Nobody Known", "/CN=somebody")
    for step, header in (("no certificate", {}), ("something else", {"ssl_client_cert": "nonsense"}), ("of Nobody Known", {"ssl_client_cert": quote(own)})):
        page = see.page(step, site.begin(site.browser(**header), EVENT_REALM, *app))
    see.add("text", bool(page.text), page.text[:200])

    # Authorities are asked for once for each realm, so an event of its own has the new one
    event = str(uuid.uuid4())
    realm = f"{TENANT_REALM}-event-{event}"
    site.admin.call("POST", "/admin/realms", {"realm": realm, "enabled": True})
    try:
        user = site.user(realm, email=f"{site.unique()}@example.org")
        flow = site.flow(realm, "certificates", [("x509-cert-classifier", {}), ("x509-user-resolution", {
            "x509-cert-auth.mapping-source-selection": "Match SubjectDN using regular expression",
            "x509-cert-auth.regular-expression": "(?:CN=)([^,]*)", "x509-cert-auth.mapper-selection": "Username or Email",
            "x509-cert-auth.timestamp-validation-enabled": "true", "x509-cert-auth.revalidate-certificate-enabled": "true",
            "x509-cert-auth.confirmation-page-disallowed": "true"})])
        app = site.client(realm, "e2e-certificates", flow)
        authority, own = certificate("An Authority", f"/CN={user['username']}")
        site.answer(f"/election-event/{event}/certificate-authorities/pem", 200, authority, type="application/x-pem-file")
        _, foreign = certificate("An Authority", f"/CN={user['username']}")
        for step, shown in (("of the authority", own), ("of another one with its name", foreign)):
            page = see.page(step, site.begin(site.browser(ssl_client_cert=quote(shown)), realm, *app))
            if page.gone:
                see.add("token", sorted(site.tokens(realm, *app, page.query.get("code", ""))))
    finally:
        site.admin.call("DELETE", f"/admin/realms/{realm}")


def flow_security_question(site, see):
    flow = site.flow(TENANT_REALM, "e2e security question", [
        ("auth-username-password-form", {}), ("security-question-authenticator", {"user-attribute": PHONE, "num-last-chars": "4"})])
    app = site.client(TENANT_REALM, "e2e-security-question", flow)
    path = f"/admin/realms/{TENANT_REALM}/authentication/required-actions/security-question-ra"
    action = site.admin.call("GET", path).json()
    site.admin.call("PUT", path, {**action, "enabled": True})
    try:
        user = admin_user(site, attributes={PHONE: ["+34600004321"]})
        for step, answer in (("wrong answer", "0000"), ("right answer", "4321")):
            browser = site.browser()
            page = see.page(f"question before the {step}", sign_in(site, browser, site.begin(browser, TENANT_REALM, *app), user))
            see.page(step, browser.submit(page, {"security-answer": answer}))
    finally:
        site.admin.call("PUT", path, {**action, "enabled": False})


def event_shape(event, user):
    """A message of the queue without what is new each time."""
    return shape(event, {"username": user["username"], "email": user["id"]})


def flow_events(site, see):
    before = len(site.events(100000))
    user = voter(site)
    browser = site.browser()
    page = sign_in(site, browser, site.begin(browser, EVENT_REALM, *VOTER_APP), user, "wrong")
    page = sign_in(site, browser, page, user)
    site.claims(EVENT_REALM, *VOTER_APP, page)
    browser.go(f"{site.url}/realms/{EVENT_REALM}/protocol/openid-connect/logout")
    time.sleep(1)
    events = site.events(100000)[before:]
    see.add("how many", len(events))
    for number, event in enumerate(events):
        see.add(f"event {number}", event_shape(event, user))


def flow_ivr_login(site, see):
    """The telephone service signs a voter in with number and PIN."""
    user = voter(site)
    path = f"/admin/realms/{EVENT_REALM}/clients"
    found = site.admin.call("GET", f"{path}?clientId=ivr-voting").json()[0]
    secret = site.admin.call("GET", f"{path}/{found['id']}/client-secret").json().get("value")
    for step, password in (("right pin", PASSWORD), ("wrong pin", "0000"), ("right pin at once after it", PASSWORD)):
        form = {"grant_type": "password", "client_id": "ivr-voting", "username": user["username"], "password": password, "scope": "openid"}
        if secret:
            form["client_secret"] = secret
        got = request("POST", f"{site.url}/realms/{EVENT_REALM}/protocol/openid-connect/token", urlencode(form), {"Content-Type": "application/x-www-form-urlencoded"})
        said = got.json() or {}
        see.add(step, {"status": got.status, **({"claims": hasura(claims(said["access_token"]))} if "access_token" in said else said)})


PICTURE = base64.b64encode(b"\xff\xd8\xff\xe0 a picture \xff\xd9").decode()


def scan(site, see):
    kept = [{"UserAttribute": "sequent.read-only.id-card-number", "process": "ocr", "attributePath": "/document_number", "type": "text"}]
    outside = f"http://{site.others}:18210"
    settings = {
        "liveness-url": "http://127.0.0.1:18210/scan", "liveness-secret": "a-secret-of-the-scanner", "face-match-url": outside,
        "document-liveness-url": outside, "ocr-types": json.dumps({"default": "passport"}), "attributes-to-validate": json.dumps({"default": []}),
        "attributes-to-store": json.dumps({"default": kept}), "max-attempts": "2", "liveness-result-wait-seconds": "2",
    }
    flow = site.flow(EVENT_REALM, "e2e scan", [("auth-username-password-form", {}), ("scanovate-authenticator", settings)])
    app = site.client(EVENT_REALM, "e2e-scan", flow)
    site.answer("/facematch11/compare_images", 200, {"success": True, "similarity": 0.9, "threshold": 0.6, "image_1_status": {"code": 0}, "image_2_status": {"code": 0}})
    fine = {"status_code": "OK", "liveness_probability": 0.95, "image_quality_warnings": []}
    site.answer("/check_liveness", 200, {"pipeline_results": [{"pipeline_name": f"default-{n}", "result": fine} for n in ("sr", "pc", "ps", "dm")]})
    root = f"{site.url}/realms/{EVENT_REALM}/identity-verification"

    def tell(service, session, status, what, secret="a-secret-of-the-scanner"):
        """What the scanner does: asks whether the session is known, then says how it ended."""
        asked = request("GET", f"{root}/{service}/verify?secret={secret}", headers={"X-token": session["token"], "case-id": session["case_id"]})
        body = {"message_type": "result", "status": status, "onprem_params": session, **what}
        told = request("POST", f"{root}/{service}/callback?secret={secret}", json.dumps(body),
                       {"Content-Type": "application/json", "x-token": session["token"]})
        return {"verify": [asked.status, asked.json()], "callback": [told.status, told.json()]}

    def seen(step, page):
        """Pages of the scan are drawn in the browser, so not all of them say what they ask for."""
        see.add(step, {"to": page.gone.split("?")[0]} if page.gone else {"status": page.status}, " / ".join(page.errors) or page.kind)
        return page

    for case in ("unreadable", "good"):
        user = voter(site, firstName="Eve", lastName="Listed")
        browser = site.browser()
        page = seen(f"{case}: page of the scan", sign_in(site, browser, site.begin(browser, EVENT_REALM, *app), user))
        links = {}
        for link in re.findall(r"http://127.0.0.1:18210/scan/[^\"'\s<>\\]+", html.unescape(page.answer.body).replace("\\/", "/").replace("\\u0026", "&")):
            path, _, query = link.partition("?")
            links[path.strip("/").rsplit("/", 1)[1]] = dict(parse_qsl(query))
        see.add(f"{case}: sessions", {name: sorted(query) for name, query in sorted(links.items())})
        for service, query in sorted(links.items()):
            session = {k: query.get(k, "") for k in ("token", "case_id")}
            if case == "unreadable":
                see.add(f"{service} with a wrong secret", tell(service, session, "completed", {}, secret="wrong"))
            fields = {"document_number": "P1234567", "first_name_english": "EVE", "last_name_english": "LISTED", "date_of_birth": "1980-02-03"}
            pictures = {"face_image": PICTURE, "input_image": PICTURE}
            read = {"front": {"processing_result": {"status": "success" if case == "good" else "failed", "fields": fields, "images": pictures}}}
            alive = {"scan": {"processing_result": {"liveness_check_passed": True, "presentation_attack_check_passed": True,
                                                    "injection_attack_check_passed": True, "image": PICTURE}}}
            see.add(f"{case}: {service}", tell(service, session, "completed", read if service == "ocr" else alive))
        plain = html.unescape(page.answer.body).replace("\\/", "/")
        holding = re.search(r'[^{}]*/capture/holding[^{}]*', plain)
        token = re.search(r'"token"\s*:\s*"([^"]+)"', holding[0]) if holding else None
        see.add(f"{case}: wants a photo of the voter with the document", bool(token))
        if token:
            for what, key, photo in (("without a session", "x", base64.b64decode(PICTURE)), ("no picture", token[1], b"text"), ("picture", token[1], base64.b64decode(PICTURE))):
                got = request("PUT", f"{root}/capture/holding", photo, {"X-Capture-Token": key, "Content-Type": "image/jpeg"})
                see.add(f"{case}: photo, {what}", {"status": got.status, "body": got.json()})
            got = request("GET", f"{root}/capture/liveness", headers={"X-Capture-Token": links["liveness"]["token"]})
            see.add(f"{case}: how the face check ended", {"status": got.status, "body": got.json(), "cache": got.header("cache-control")})
        site.forget()
        page = seen(f"{case}: the browser goes on", browser.submit(page, {"action": "capture"}))
        see.add(f"{case}: can try again", "retry" in page.answer.body)
        see.add(f"{case}: asked outside", sorted({e["path"] for e in site.got("http", wait=1) if "face" in e["path"] or "live" in e["path"] or "read" in e["path"]}))
        if case == "good" and page.forms:
            page = seen("good: confirmed", browser.submit(page, {"action": "confirm"}))


def flow_document_scan(site, see):
    """The page of the scan, and what the scanner and the browser tell the server, for a good and for an unreadable document."""
    look = site.admin.call("GET", f"/admin/realms/{EVENT_REALM}").json().get("loginTheme", "")
    site.realm(EVENT_REALM, loginTheme="sequent-ui-voting")  # the only one that has the page
    try:
        scan(site, see)
    finally:
        site.realm(EVENT_REALM, loginTheme=look)
