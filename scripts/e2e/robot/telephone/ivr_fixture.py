# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""The IVR parts a telephone event needs, taken from the public telephone fixture.

The battery's event (packages/voting-load/fixtures/election.json) already has the
`ivr-service` and `ivr-voting` clients and the "ivr direct grant - dob pin" flow, but no
`service-account-ivr-service` user: Keycloak then creates that service account with the
default roles only and no `tenant-id`, so the service token carries neither the roles the
IVR reads with nor `x-hasura-tenant-id`. The public telephone fixture
(packages/step-cli/scripts/telephone-load-test-inputs/election-event.json, used by the
telephone load-testing guide) carries the user and the event's IVR annotations; this module
copies exactly those parts and checks, field for field, that the clients, the flow and the
service-account user equal the canonical ones. Client secrets stay masked in both files:
windmill gives the imported realm the secrets of its own environment, or generates them
(windmill services/import/import_election_event.rs:949-962).
"""

import copy
import json
import re
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[4]
CANONICAL = ROOT / "packages/step-cli/scripts/telephone-load-test-inputs/election-event.json"
CLIENT_IDS = ("ivr-service", "ivr-voting")
SERVICE_USER = "service-account-ivr-service"
EVENT_ANNOTATIONS = ("ivr:config", "ivr:prompts", "ivr:phone-number")
# Per-export values, not configuration: the secret is masked and replaced at import, its
# creation time and the user's id and creation time are the source realm's.
CLIENT_VOLATILE = ("secret",)
CLIENT_VOLATILE_ATTRIBUTES = ("client.secret.creation.time",)
USER_VOLATILE = ("id", "createdTimestamp", "credentials")


def canonical():
    return json.loads(CANONICAL.read_text())


def clients(document):
    realm = document["keycloak_event_realm"]
    return [c for c in realm["clients"] if c["clientId"] in CLIENT_IDS]


def service_user(document):
    users = document["keycloak_event_realm"].get("users") or []
    found = [u for u in users if u.get("username") == SERVICE_USER]
    return found[0] if found else None


def _client(client):
    kept = {k: v for k, v in client.items() if k not in CLIENT_VOLATILE}
    attributes = {k: v for k, v in (client.get("attributes") or {}).items() if k not in CLIENT_VOLATILE_ATTRIBUTES}
    kept["attributes"] = attributes
    return kept


def _flows(document):
    """The flows the IVR clients bind (their overrides) and every subflow they reach."""
    realm = document["keycloak_event_realm"]
    by_id = {f["id"]: f for f in realm.get("authenticationFlows") or []}
    by_alias = {f["alias"]: f for f in by_id.values()}
    todo = [by_id[i] for c in clients(document) for i in (c.get("authenticationFlowBindingOverrides") or {}).values()]
    seen = {}
    while todo:
        flow = todo.pop()
        if flow["alias"] in seen:
            continue
        seen[flow["alias"]] = flow
        todo += [by_alias[e["flowAlias"]] for e in flow.get("authenticationExecutions") or [] if e.get("flowAlias")]
    configs = {c["alias"]: c for c in realm.get("authenticatorConfig") or []}
    used = {e["authenticatorConfig"] for f in seen.values() for e in f.get("authenticationExecutions") or []
            if e.get("authenticatorConfig")}  # fmt: skip
    return seen, {alias: configs.get(alias) for alias in used}


def _user(user, tenant_id):
    kept = {k: v for k, v in user.items() if k not in USER_VOLATILE}
    kept["attributes"] = dict(kept.get("attributes") or {}, **{"tenant-id": [tenant_id]})
    return kept


def parts(document, tenant_id):
    """What must equal the canonical fixture: clients, flows, the service user, its roles."""
    realm = document["keycloak_event_realm"]
    user = service_user(document)
    roles = {r["name"] for r in (realm.get("roles") or {}).get("realm") or []}
    return {
        "clients": sorted((_client(c) for c in clients(document)), key=lambda c: c["clientId"]),
        "flows": _flows(document),
        "service_user": _user(user, tenant_id) if user else None,
        "service_roles_defined": sorted(r for r in (user or {}).get("realmRoles") or [] if r in roles),
    }


def apply_parts(document, source, tenant_id):
    """Add the canonical service-account user (for this tenant) and event IVR annotations."""
    realm = document["keycloak_event_realm"]
    user = _user(service_user(source), tenant_id)
    realm["users"] = [u for u in realm.get("users") or [] if u.get("username") != SERVICE_USER] + [copy.deepcopy(user)]
    annotations = document["election_event"].setdefault("annotations", {}) or {}
    document["election_event"]["annotations"] = annotations
    for key in EVENT_ANNOTATIONS:
        annotations[key] = source["election_event"]["annotations"][key]
    return document


def check_parts(document, source, tenant_id):
    mine, theirs = parts(document, tenant_id), parts(source, tenant_id)
    differing = [name for name in theirs if mine[name] != theirs[name]]
    if differing:
        raise AssertionError(f"The telephone event's IVR {', '.join(differing)} differ from {CANONICAL.name}")
    wanted = service_user(source)["realmRoles"]
    if theirs["service_roles_defined"] != sorted(wanted):
        raise AssertionError("The canonical service account names realm roles its realm does not define")


def diagnose(token_status, token_error, read_status, body):
    """A setup finding when the ivr-service client cannot read the event, else None.

    Only status codes and error codes are named; no message text, token or body."""
    if token_status != 200:
        return (
            f"The ivr-service token was refused (HTTP {token_status}, {token_error or 'no error code'}): "
            "check the client secret the operator supplied against the one windmill gave this realm."
        )
    errors = (body or {}).get("errors") or []
    # Hasura REST returns a top-level code. GraphQL puts it under each error's extensions.
    reported = [(e.get("extensions") or {}).get("code") for e in errors]
    reported.append((body or {}).get("code"))
    codes = sorted({code for code in reported if isinstance(code, str) and re.fullmatch(r"[a-z][a-z0-9-]{0,63}", code)})
    if "invalid-jwt" in codes:
        return (
            f"Hasura refused the ivr-service token as invalid-jwt (HTTP {read_status}): its signing key is "
            "not yet in the published key set Hasura reads; a permission error would say access-denied."
        )
    if read_status != 200 or errors:
        return (
            f"The ivr-service read of the election event failed (HTTP {read_status}, codes {codes or 'none'}): "
            "check the service account's roles and tenant-id (see the telephone README)."
        )
    if not (body or {}).get("election_event"):
        return (
            "The ivr-service read of the election event returned no row: the token's tenant or role does "
            "not reach this event."
        )
    return None


def probe(keycloak_url, realm, client_id, secret, hasura_url, event_id, timeout=30):
    """Read the event the way the IVR does: a client-credentials token from the event realm,
    then Hasura's IvrGetElectionEvent REST endpoint (hasura/metadata/rest_endpoints.yaml:29-36).
    Returns diagnose()'s finding."""
    token_url = f"{keycloak_url.rstrip('/')}/realms/{realm}/protocol/openid-connect/token"
    form = urllib.parse.urlencode(
        {"grant_type": "client_credentials", "client_id": client_id, "client_secret": secret}
    ).encode()
    status, answer = _request(urllib.request.Request(token_url, data=form, method="POST"), timeout)
    if status != 200:
        return diagnose(status, (answer or {}).get("error"), None, None)
    token = answer["access_token"]
    base = hasura_url.removesuffix("/v1/graphql").rstrip("/")
    read = urllib.request.Request(
        f"{base}/api/rest/ivr/election-events/{event_id}",
        headers={"Authorization": f"Bearer {token}", "X-Hasura-Role": "election-event-read"},
    )
    read_status, body = _request(read, timeout)
    return diagnose(200, None, read_status, body)


def _request(request, timeout):
    try:
        with urllib.request.urlopen(request, timeout=timeout) as response:
            return response.status, json.loads(response.read() or b"{}")
    except urllib.error.HTTPError as error:
        try:
            return error.code, json.loads(error.read() or b"{}")
        except ValueError:
            return error.code, {}
