# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only

"""Shared settings and helpers for the Keycloak upgrade tests (standard library only).

Every setting can be overridden from the environment; the defaults match the dev container
(.devcontainer/.env). See README.md.
"""

import base64
import hashlib
import html
import json
import os
import re
import secrets
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Callable, Optional

TENANT_ID = os.environ.get("TENANT_ID", "90505c8a-23a9-4cdf-a26b-4e19f6a097d5")
KEYCLOAK_URL = os.environ.get("KEYCLOAK_URL", "http://keycloak:8090")
KEYCLOAK_BROWSER_URL = os.environ.get("KEYCLOAK_BROWSER_URL", "http://localhost:8090")
KEYCLOAK_MTLS_URL = os.environ.get("KEYCLOAK_MTLS_URL", "https://127.0.0.1:8443")
# Where KEYCLOAK_MTLS_URL is served from inside the dev container.
KEYCLOAK_NGINX_HOST = os.environ.get("KEYCLOAK_NGINX_HOST", "keycloak-nginx:8443")
# How Keycloak reaches itself, for the token and JWKS calls of IdPs that broker to another realm.
KEYCLOAK_SELF_URL = os.environ.get("KEYCLOAK_SELF_URL", "http://127.0.0.1:8090")
KEYCLOAK_ADMIN = os.environ.get("KEYCLOAK_ADMIN", "admin")
KEYCLOAK_ADMIN_PASSWORD = os.environ.get("KEYCLOAK_ADMIN_PASSWORD", "admin")
HASURA_ENDPOINT = os.environ.get(
    "HASURA_ENDPOINT", "http://graphql-engine:8080/v1/graphql"
)
HASURA_GRAPHQL_ADMIN_SECRET = os.environ.get("HASURA_GRAPHQL_ADMIN_SECRET", "admin")
HARVEST_DOMAIN = os.environ.get("HARVEST_DOMAIN", "harvest:8400")
VOTING_PORTAL_URL = os.environ.get("VOTING_PORTAL_URL", "http://localhost:3000")
ADMIN_PORTAL_URL = os.environ.get("ADMIN_PORTAL_URL", "http://localhost:3002")
OUT = Path(
    os.environ.get(
        "KEYCLOAK_UPGRADE_TESTS_OUT",
        os.path.join(tempfile.gettempdir(), "keycloak-upgrade-tests"),
    )
)

TENANT_REALM = f"tenant-{TENANT_ID}"
STATE_FILE = OUT / "state.json"
TEST_ADMIN = "upgrade-tests-admin"
TEST_ADMIN_PASSWORD_KEY = f"test_admin_password_{TENANT_ID}"
TASK_FINAL_STATUSES = {"SUCCESS", "FAILED", "ERROR", "CANCELLED"}

OUT.mkdir(parents=True, exist_ok=True)


def event_realm(event_id: str) -> str:
    return f"tenant-{TENANT_ID}-event-{event_id}"


# --- state shared between the scripts of one run


def load_state() -> dict:
    return json.loads(STATE_FILE.read_text()) if STATE_FILE.exists() else {}


def _write_state(state: dict) -> None:
    """Replaces the file in one step: an interrupted write would lose what is left to clean up."""
    partial = STATE_FILE.with_suffix(".partial")
    partial.write_text(json.dumps(state, indent=2))
    partial.replace(STATE_FILE)


def save_state(**values: Any) -> None:
    state = load_state()
    state.update(values)
    _write_state(state)


def forget_state(*keys: str) -> None:
    state = load_state()
    for key in keys:
        state.pop(key, None)
    _write_state(state)


def require_state(*keys: str) -> dict:
    state = load_state()
    missing = [key for key in keys if key not in state]
    if missing:
        sys.exit(
            f"{STATE_FILE} lacks {', '.join(missing)}: run the setup scripts first"
        )
    return state


# --- HTTP


@dataclass
class Response:
    status: int
    body: str
    headers: dict
    cookies: list[str] = field(default_factory=list)

    def json(self) -> Any:
        return json.loads(self.body) if self.body else None


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args: Any, **kwargs: Any) -> None:
        return None


def http(
    method: str,
    url: str,
    *,
    json_body: Any = None,
    form: Optional[dict] = None,
    headers: Optional[dict] = None,
    follow_redirects: bool = True,
) -> Response:
    data = None
    request_headers = dict(headers or {})
    if json_body is not None:
        data = json.dumps(json_body).encode()
        request_headers["content-type"] = "application/json"
    elif form is not None:
        data = urllib.parse.urlencode(form).encode()
    request = urllib.request.Request(
        url, data=data, method=method, headers=request_headers
    )
    opener = urllib.request.build_opener(*([] if follow_redirects else [_NoRedirect]))
    try:
        response = opener.open(request, timeout=60)
    except urllib.error.HTTPError as error:
        response = error
    with response:
        return Response(
            response.status,
            response.read().decode(),
            dict(response.headers),
            response.headers.get_all("Set-Cookie") or [],
        )


_TOKEN_REUSE_SECONDS = 30
_tokens: dict = {}


def _token(realm: str, request: Callable[[], Response]) -> str:
    """The realm's cached access token, or a new one from `request` (a token endpoint call)."""
    cached = _tokens.get(realm)
    if cached and cached[1] > time.monotonic():
        return cached[0]
    response = request()
    if response.status != 200:
        raise RuntimeError(f"token request in {realm} failed: HTTP {response.status}")
    token = response.json()["access_token"]
    _tokens[realm] = (token, time.monotonic() + _TOKEN_REUSE_SECONDS)
    return token


def _token_endpoint(realm: str, **form: str) -> Response:
    return http(
        "POST",
        f"{KEYCLOAK_URL}/realms/{realm}/protocol/openid-connect/token",
        form=form,
    )


def master_token() -> str:
    return _token(
        "master",
        lambda: _token_endpoint(
            "master",
            grant_type="password",
            client_id="admin-cli",
            username=KEYCLOAK_ADMIN,
            password=KEYCLOAK_ADMIN_PASSWORD,
        ),
    )


def auth_path(
    realm: str, client_id: str, redirect_uri: str, verifier: Optional[str] = None
) -> str:
    """Path of an authorization request with PKCE, which the portals' clients require."""
    digest = hashlib.sha256((verifier or secrets.token_urlsafe(48)).encode()).digest()
    query = urllib.parse.urlencode(
        {
            "client_id": client_id,
            "redirect_uri": redirect_uri,
            "response_type": "code",
            "scope": "openid",
            "code_challenge": base64.urlsafe_b64encode(digest).rstrip(b"=").decode(),
            "code_challenge_method": "S256",
        }
    )
    return f"/realms/{realm}/protocol/openid-connect/auth?{query}"


def _admin_portal_login() -> Response:
    """Logs the test admin in like the admin portal: the realm's login form, then the code for a
    token. The portal's client accepts no password grant."""
    username, password = test_admin()
    verifier = secrets.token_urlsafe(48)
    redirect_uri = f"{ADMIN_PORTAL_URL}/"
    page = http(
        "GET",
        KEYCLOAK_URL + auth_path(TENANT_REALM, "admin-portal", redirect_uri, verifier),
    )
    form = re.search(r'<form[^>]*\bid="kc-form-login"[^>]*>', page.body)
    action = form and re.search(r'\baction="([^"]+)"', form.group())
    if not action:
        raise RuntimeError(f"no admin login form in {TENANT_REALM}: HTTP {page.status}")
    # The form points at Keycloak's public hostname: keep the request on KEYCLOAK_URL.
    target = urllib.parse.urlsplit(html.unescape(action.group(1)))
    answer = http(
        "POST",
        f"{KEYCLOAK_URL}{target.path}?{target.query}",
        form={"username": username, "password": password},
        headers={"Cookie": "; ".join(c.split(";")[0] for c in page.cookies)},
        follow_redirects=False,
    )
    location = urllib.parse.urlsplit(answer.headers.get("Location", ""))
    code = urllib.parse.parse_qs(location.query).get("code")
    if not code:
        raise RuntimeError(
            f"login of {username} in {TENANT_REALM} failed: HTTP {answer.status} {location.path}"
        )
    return _token_endpoint(
        TENANT_REALM,
        grant_type="authorization_code",
        client_id="admin-portal",
        redirect_uri=redirect_uri,
        code=code[0],
        code_verifier=verifier,
    )


def admin_token() -> str:
    """The test admin of the tenant, as the admin portal logs in."""
    return _token(TENANT_REALM, _admin_portal_login)


def keycloak(method: str, path: str, body: Any = None) -> Response:
    """Keycloak admin REST API (path under /admin/realms) as the master admin."""
    return http(
        method,
        f"{KEYCLOAK_URL}/admin/realms{path}",
        json_body=body,
        headers={"Authorization": f"Bearer {master_token()}"},
    )


def test_admin() -> tuple[str, str]:
    """Username and password of the suite's own tenant administrator, created on first use.

    It has no email or mobile number, so the admin login sends it no one-time code, and it owns an
    authenticator app credential, so the login doesn't ask it to set up a second factor.
    """
    password = load_state().get(TEST_ADMIN_PASSWORD_KEY)
    admin_id = user_id(TENANT_REALM, TEST_ADMIN)
    if password and admin_id:
        return TEST_ADMIN, password
    if admin_id:
        keycloak("DELETE", f"/{TENANT_REALM}/users/{admin_id}")
    password = f"Aa1-{secrets.token_urlsafe(24)}"
    created = keycloak(
        "POST",
        f"/{TENANT_REALM}/users",
        {
            "username": TEST_ADMIN,
            "enabled": True,
            "firstName": "Upgrade",
            "lastName": "Tests",
            "attributes": {"tenant-id": [TENANT_ID]},
            "groups": ["/admin"],
            "credentials": [
                {"type": "password", "value": password, "temporary": False},
                {
                    "type": "otp",
                    "credentialData": json.dumps(
                        {
                            "subType": "totp",
                            "digits": 6,
                            "counter": 0,
                            "period": 30,
                            "algorithm": "HmacSHA1",
                        }
                    ),
                    "secretData": json.dumps({"value": secrets.token_hex(16)}),
                },
            ],
        },
    )
    if created.status != 201:
        raise RuntimeError(
            f"could not create {TEST_ADMIN}: HTTP {created.status} {created.body}"
        )
    save_state(**{TEST_ADMIN_PASSWORD_KEY: password})
    return TEST_ADMIN, password


def delete_test_admin(checks: "Checks") -> None:
    """Call it last in a cleanup: the other deletions run as this user."""
    admin_id = user_id(TENANT_REALM, TEST_ADMIN)
    if admin_id:
        keycloak("DELETE", f"/{TENANT_REALM}/users/{admin_id}")
    if checks.check(
        "test admin deleted", user_id(TENANT_REALM, TEST_ADMIN) is None, ""
    ):
        _tokens.pop(TENANT_REALM, None)
        forget_state(TEST_ADMIN_PASSWORD_KEY)


def graphql(query: str, variables: Optional[dict] = None) -> dict:
    """Hasura as the test admin, so actions go through harvest (and the Rust Keycloak admin
    client) exactly as the admin portal does."""
    return http(
        "POST",
        HASURA_ENDPOINT,
        json_body={"query": query, "variables": variables or {}},
        headers={"Authorization": f"Bearer {admin_token()}"},
    ).json()


def graphql_admin(query: str, variables: Optional[dict] = None) -> dict:
    """Hasura with the admin secret (direct table access)."""
    return http(
        "POST",
        HASURA_ENDPOINT,
        json_body={"query": query, "variables": variables or {}},
        headers={"x-hasura-admin-secret": HASURA_GRAPHQL_ADMIN_SECRET},
    ).json()


def user_id(realm: str, username: str) -> Optional[str]:
    """The user's id, or None when the user or the realm doesn't exist."""
    response = keycloak(
        "GET", f"/{realm}/users?username={urllib.parse.quote(username)}&exact=true"
    )
    if response.status == 404:
        return None
    if response.status != 200:
        raise RuntimeError(
            f"could not look up {username} in {realm}: HTTP {response.status}"
        )
    users = response.json()
    return users[0]["id"] if users else None


def wait_task(task_id: Optional[str], timeout_seconds: int = 300) -> Optional[str]:
    """Waits for a windmill task and returns its final status."""
    if not task_id:
        return None
    status = None
    deadline = time.monotonic() + timeout_seconds
    while time.monotonic() < deadline:
        result = graphql_admin(
            "query($id:uuid!,$t:uuid!){sequent_backend_tasks_execution_by_pk(id:$id,tenant_id:$t){execution_status}}",
            {"id": task_id, "t": TENANT_ID},
        )
        task = (result.get("data") or {}).get(
            "sequent_backend_tasks_execution_by_pk"
        ) or {}
        status = task.get("execution_status")
        if status in TASK_FINAL_STATUSES:
            break
        time.sleep(2)
    return status


# --- results


def data(result: dict, field: str) -> Any:
    """A GraphQL result field, or None when the request returned errors."""
    if result.get("errors"):
        return None
    return (result.get("data") or {}).get(field)


def errors(result: dict) -> str:
    return json.dumps(result.get("errors") or result)[:400]


class Checks:
    def __init__(self) -> None:
        self.failures = 0

    def check(self, label: str, ok: bool, detail: Any = "") -> bool:
        if not ok:
            self.failures += 1
        text = detail if isinstance(detail, str) else json.dumps(detail)
        print(f"{'PASS' if ok else 'FAIL'}  {label:<48} {text[:260]}", flush=True)
        return ok

    def skip(self, label: str, reason: str) -> None:
        print(f"SKIP  {label:<48} {reason}", flush=True)

    def note(self, text: str) -> None:
        print(f"NOTE  {text}", flush=True)

    def step(self, label: str, run: Callable[[], Any]) -> None:
        """Runs a check that raises on failure and returns a detail on success."""
        try:
            self.check(label, True, run() or "")
        except (
            Exception
        ) as error:  # noqa: BLE001 - every failure is reported, not raised
            self.check(
                label, False, str(error).splitlines()[0] if str(error) else repr(error)
            )

    def attempt(self, label: str, run: Callable[[], Any]) -> None:
        """Runs one part of a cleanup: an error is a failed check and the next part still runs."""
        try:
            run()
        except (
            Exception
        ) as error:  # noqa: BLE001 - every failure is reported, not raised
            self.check(label, False, str(error) or repr(error))

    def finish(self) -> int:
        print(f"FAILURES={self.failures}", flush=True)
        return 0 if self.failures == 0 else 1


# --- election events


def election_event_exists(event_id: str) -> bool:
    result = graphql_admin(
        "query($id:uuid!){sequent_backend_election_event_by_pk(id:$id){id}}",
        {"id": event_id},
    )
    # Without data (GraphQL errors, or an error page) the answer says nothing about the event.
    if result.get("errors") or not result.get("data"):
        raise RuntimeError(
            f"could not look up election event {event_id}: {errors(result)}"
        )
    return data(result, "sequent_backend_election_event_by_pk") is not None


def delete_leftover_realm(checks: Checks, event_id: str) -> bool:
    """For an event that is already gone: its realm stays when the delete task failed half way."""
    status = keycloak("DELETE", f"/{event_realm(event_id)}").status
    return checks.check("event realm removed", status in (204, 404), f"HTTP {status}")


def delete_election_event(checks: Checks, event_id: str) -> bool:
    """Deletes an election event through harvest, waits for the windmill task and checks that
    Keycloak no longer has the event realm. Returns True when all of that succeeded."""
    result = graphql(
        "mutation($e:String!){delete_election_event(election_event_id:$e){error_msg task_execution{id}}}",
        {"e": event_id},
    )
    deleted = data(result, "delete_election_event") or {}
    accepted = checks.check(
        "delete_election_event",
        bool(deleted) and not deleted.get("error_msg"),
        deleted or errors(result),
    )
    status = wait_task((deleted.get("task_execution") or {}).get("id"))
    finished = checks.check("delete task", status == "SUCCESS", status)
    realm_status = keycloak("GET", f"/{event_realm(event_id)}").status
    removed = checks.check(
        "event realm removed", realm_status == 404, f"HTTP {realm_status}"
    )
    return accepted and finished and removed
