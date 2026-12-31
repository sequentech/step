#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""prepare.py SERVER [without-codes]: what an administrator does after the import of the realms of the development container.

The addresses of the portals differ here, the user `admin` gets a password and need not change it, and there are three voters.
It can run again.

`without-codes` switches off the parts of the two browser flows that ask for a code, and the action that makes
administrators set up a second factor, for a program that cannot send codes yet. Whoever logs in then needs the password only, so this says nothing about the second factor.
"""

import json
import sys
from urllib.error import HTTPError
from urllib.parse import urlencode
from urllib.request import Request, urlopen

SERVER = sys.argv[1]
TENANT = "90505c8a-23a9-4cdf-a26b-4e19f6a097d5"
EVENT = "33f18502-a67c-4853-8333-a58630663559"
AREA = "bbbbbbbb-0000-4000-8000-000000000001"
ELECTION = "eeeeeeee-0000-4000-8000-000000000001"
ADMINS, VOTERS = f"tenant-{TENANT}", f"tenant-{TENANT}-event-{EVENT}"


def token():
    form = {"grant_type": "password", "client_id": "admin-cli", "username": "admin", "password": "admin"}
    with urlopen(f"{SERVER}/realms/master/protocol/openid-connect/token", urlencode(form).encode()) as answer:
        return json.load(answer)["access_token"]


BEARER = token()


def ask(method, path, body=None, fine=()):
    data = None if body is None else json.dumps(body).encode()
    request = Request(f"{SERVER}/admin/realms/{path}", data, {"Authorization": f"Bearer {BEARER}", "Content-Type": "application/json"}, method=method)
    try:
        with urlopen(request) as answer:
            text = answer.read()
            return json.loads(text) if text else None
    except HTTPError as error:
        if error.code in fine:
            return None
        sys.exit(f"{method} {path}: {error.code} {error.read().decode()}")


def portal(realm, client_id, home):
    client = ask("GET", f"{realm}/clients?clientId={client_id}")[0]
    client |= {"rootUrl": home, "redirectUris": sorted({*client["redirectUris"], f"{home}/*"})}
    ask("PUT", f"{realm}/clients/{client['id']}", client)


def user(realm, name, password, **values):
    found = ask("GET", f"{realm}/users?exact=true&username={name}")
    if found:
        ask("PUT", f"{realm}/users/{found[0]['id']}", found[0] | values)
    else:
        ask("POST", f"{realm}/users", {"username": name, "enabled": True, **values})
        found = ask("GET", f"{realm}/users?exact=true&username={name}")
    ask("PUT", f"{realm}/users/{found[0]['id']}/reset-password", {"type": "password", "value": password, "temporary": False})
    return found[0]["id"]


def codes(realm, *parts):
    """The parts of the browser flow that ask for a code: as in the file, or switched off."""
    wanted = "DISABLED" if "without-codes" in sys.argv[2:] else "CONDITIONAL"
    path = f"{realm}/authentication/flows/sequent%20browser%20flow/executions"
    for step in ask("GET", path):
        if step["displayName"] in parts and step["requirement"] != wanted:
            ask("PUT", path, step | {"requirement": wanted})
            print(f"{realm}: '{step['displayName']}' is {wanted} now", file=sys.stderr)


portal(ADMINS, "admin-portal", "http://localhost:18220")
portal(VOTERS, "voting-portal", "http://localhost:18221")
for realm in (ADMINS, VOTERS):
    ask("PUT", realm, {"smtpServer": {"host": "localhost", "port": "18211", "from": "portals@example.org"}})
# Who has an address gets a code by mail; who has no second factor would have to set one up first
address = "admin@example.org"
user(ADMINS, "admin", "admin", requiredActions=[], firstName="Ada", lastName="Admin", email=address, emailVerified=True, attributes={"tenant-id": [TENANT]})
for number in range(1, 4):
    # The second one has chosen to get codes by mail, which the flow then asks for
    channel = {"sequent.read-only.message-channel": ["EMAIL"]} if number == 2 else {}
    voter = user(
        VOTERS, f"voter{number}", "correct horse", firstName=f"Vera{number}", lastName="Voter", email=f"voter{number}@example.org", emailVerified=True,
        attributes={"tenant-id": [TENANT], "area-id": [AREA], "authorized-election-ids": [ELECTION], **channel},
    )
    group = next(g for g in ask("GET", f"{VOTERS}/groups") if g["name"] == "voter")
    ask("PUT", f"{VOTERS}/users/{voter}/groups/{group['id']}")
setup = ask("GET", f"{ADMINS}/authentication/required-actions/mfa-method-selector")
if setup["enabled"] == ("without-codes" in sys.argv[2:]):
    setup["enabled"] = not setup["enabled"]
    ask("PUT", f"{ADMINS}/authentication/required-actions/mfa-method-selector", setup)
    print(f"{ADMINS}: 'mfa-method-selector' is {'on' if setup['enabled'] else 'off'} now", file=sys.stderr)
codes(ADMINS, "Email Message OTP Subflow", "Mobile Message OTP Subflow")
codes(VOTERS, "message channel OTP")
