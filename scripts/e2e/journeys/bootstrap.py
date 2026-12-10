# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

"""Wait for a fresh stack's super tenant, then prepare its administrator and trustees.

Exit status 0 means ready, 3 means the JWKS is published but Hasura still
rejects tenant tokens (scripts/e2e/run.sh then restarts graphql-engine once).
"""

import json
import shutil
import time
import tomllib

from .client import (
    ENV,
    OUTPUT,
    ROOT,
    S3_URL,
    TENANT_ID,
    TENANT_REALM,
    Hasura,
    Keycloak,
    PasswordGrantError,
    StepCli,
    http_get,
    wait_until,
)

TRUSTEES = ("trustee1", "trustee2")
HASURA_RESTART_NEEDED = 3


def realm_signing_kids():
    """Key IDs Keycloak signs the tenant realm's tokens with."""
    response = http_get(
        f"{ENV['KEYCLOAK_URL']}/realms/{TENANT_REALM}/protocol/openid-connect/certs"
    )
    if response.status != 200:
        return set()
    return {key["kid"] for key in response.json()["keys"] if key.get("use") == "sig"}


def published_kids():
    response = http_get(
        f"{S3_URL}/{ENV['AWS_S3_PUBLIC_BUCKET']}/{ENV['AWS_S3_JWKS_CERTS_PATH']}"
    )
    if response.status != 200:
        return set()
    try:
        return {key["kid"] for key in response.json()["keys"]}
    except json.JSONDecodeError:
        return set()


def tenant_row():
    rows = Hasura.admin().query(
        "query($id: uuid!) { sequent_backend_tenant(where: {id: {_eq: $id}}) { id slug } }",
        {"id": TENANT_ID},
    )["sequent_backend_tenant"]
    return rows[0] if rows else None


def email_otp_config(keycloak):
    """The authenticator config of the tenant browser flow's email OTP step."""
    flow = keycloak.admin("GET", TENANT_REALM)["browserFlow"]
    executions = keycloak.admin(
        "GET",
        f"{TENANT_REALM}/authentication/flows/{flow.replace(' ', '%20')}/executions",
    )
    in_email_subflow = False
    for execution in executions:
        if execution.get("authenticationFlow"):
            in_email_subflow = execution["displayName"] == "Email Message OTP Subflow"
        elif (
            in_email_subflow
            and execution.get("providerId") == "message-otp-authenticator"
        ):
            return keycloak.admin(
                "GET",
                f"{TENANT_REALM}/authentication/config/{execution['authenticationConfig']}",
            )
    raise AssertionError(f"No email OTP step in the {flow} flow")


def set_password(keycloak, username, password):
    """Give a seeded platform account its initial password, as an operator would.

    The realm template carries no passwords and asks the account owner to choose
    one. A password that is already set stays.
    """
    user = keycloak.user(TENANT_REALM, username)
    path = f"{TENANT_REALM}/users/{user['id']}"
    credentials = keycloak.admin("GET", f"{path}/credentials")
    if any(credential["type"] == "password" for credential in credentials):
        return
    keycloak.admin(
        "PUT",
        f"{path}/reset-password",
        {"type": "password", "value": password, "temporary": False},
        expect=(204,),
    )


def set_admin_password(keycloak):
    set_password(keycloak, ENV["ADMIN_USERNAME"], ENV["ADMIN_PASSWORD"])


def enroll_mfa(keycloak, username, password):
    """Complete a seeded platform account's first login, as an operator would.

    Tenants require two-factor enrollment, and a password grant fails with
    "Account is not fully set up" until it is done. Complete the required profile
    fields, then one browser login passes the email OTP step using the
    authenticator's own test mode, which then records the message-otp
    credential. The test mode is switched back off afterwards.
    """
    user = keycloak.user(TENANT_REALM, username)
    path = f"{TENANT_REALM}/users/{user['id']}"
    if any(
        c["type"] == "message-otp" for c in keycloak.admin("GET", f"{path}/credentials")
    ):
        return False
    if any(not user.get(field) for field in ("email", "firstName", "lastName")):
        profile = {
            key: value for key, value in user.items() if key != "userProfileMetadata"
        }
        profile.update(
            email=user.get("email") or f"{username}@example.invalid",
            emailVerified=True,
            firstName=user.get("firstName") or username,
            lastName=user.get("lastName") or "E2E",
        )
        keycloak.admin("PUT", path, profile, expect=(204,))
    config = email_otp_config(keycloak)
    original = config["config"].get("test-mode", "false")
    config["config"]["test-mode"] = "true"
    keycloak.admin(
        "PUT",
        f"{TENANT_REALM}/authentication/config/{config['id']}",
        config,
        expect=(204,),
    )
    try:
        keycloak.browser_login(
            TENANT_REALM,
            "admin-portal",
            "http://127.0.0.1:3002/",
            username,
            password,
            otp=config["config"].get("test-mode-code", "123456"),
        )
    finally:
        config["config"]["test-mode"] = original
        keycloak.admin(
            "PUT",
            f"{TENANT_REALM}/authentication/config/{config['id']}",
            config,
            expect=(204,),
        )
    credentials = keycloak.admin("GET", f"{path}/credentials")
    if not any(c["type"] == "message-otp" for c in credentials):
        raise AssertionError(
            f"Login for {username} did not enroll a message-otp credential: {credentials}"
        )
    return True


def enroll_admin_mfa(keycloak):
    try:
        admin_token(keycloak)
    except PasswordGrantError as error:
        if (error.code, error.description) != (
            "invalid_grant",
            "Account is not fully set up",
        ):
            raise
        return enroll_mfa(keycloak, ENV["ADMIN_USERNAME"], ENV["ADMIN_PASSWORD"])
    return False


def configure_api_client(keycloak):
    """Give this isolated stack's generated client the synthetic fixture secret.

    Tenant creation rotates client secrets, so the template secret is not the
    credential of the new realm. The administrator uses
    this configured value for authenticated step-cli commands.
    """
    clients = keycloak.admin("GET", f"{TENANT_REALM}/clients?clientId=api-key-client")
    if len(clients) != 1:
        raise AssertionError(f"Expected one api-key-client in {TENANT_REALM}")
    keycloak.admin(
        "PUT",
        f"{TENANT_REALM}/clients/{clients[0]['id']}",
        {"enabled": True, "secret": ENV["API_KEY_CLIENT_SECRET"]},
        expect=(204,),
    )


def admin_token(keycloak):
    """An administrator token from the API key client, the one step-cli uses."""
    return keycloak.password_grant(
        TENANT_REALM,
        "api-key-client",
        ENV["ADMIN_USERNAME"],
        ENV["ADMIN_PASSWORD"],
        ENV["API_KEY_CLIENT_SECRET"],
    )["access_token"]


def hasura_accepts_admin_token(keycloak):
    result = Hasura(token=admin_token(keycloak)).execute(
        "{ sequent_backend_tenant { id } }"
    )
    if result.get("errors"):
        return None
    return [row["id"] for row in result["data"]["sequent_backend_tenant"]] == [
        TENANT_ID
    ]


def configure_step_cli(cli):
    cli.step(
        "config",
        "--tenant-id", TENANT_ID,
        "--endpoint-url", ENV["HASURA_ENDPOINT"],
        "--keycloak-url", ENV["KEYCLOAK_URL"],
        "--keycloak-user", ENV["ADMIN_USERNAME"],
        "--keycloak-password", ENV["ADMIN_PASSWORD"],
        "--keycloak-client-id", "api-key-client",
        "--keycloak-client-secret", ENV["API_KEY_CLIENT_SECRET"],
    )  # fmt: skip


def seed_trustees(cli):
    """Register the public signing keys used by the two Braid processes."""
    existing = Hasura.admin().query(
        """query ($tenant: uuid!) {
          sequent_backend_trustee(where: {tenant_id: {_eq: $tenant}}) { name public_key }
        }""",
        {"tenant": TENANT_ID},
    )["sequent_backend_trustee"]
    keys = {row["name"]: row["public_key"] for row in existing}
    unexpected = set(keys) - set(TRUSTEES)
    if unexpected:
        raise AssertionError(
            f"Unexpected trustees in the isolated tenant: {sorted(unexpected)}"
        )
    for name in TRUSTEES:
        with (ROOT / f"packages/braid/scripts/{name}.toml").open("rb") as config:
            key = tomllib.load(config)["signing_key_pk"]
        if name in keys:
            if keys[name] != key:
                raise AssertionError(f"{name} is registered with a different Braid key")
        else:
            cli.step("create-trustee", "--name", name, "--public-key", key)


def main():
    OUTPUT.mkdir(parents=True, exist_ok=True)
    started = time.monotonic()
    timings = {}

    def mark(step):
        timings[step] = round(time.monotonic() - started, 1)
        print(f"bootstrap: {step} after {timings[step]}s", flush=True)

    keycloak = Keycloak()
    wait_until("the super tenant row", tenant_row, timeout=600, interval=3)
    mark("tenant row")
    kids = wait_until("the tenant realm signing keys", realm_signing_kids, timeout=300)
    wait_until(
        "the tenant realm keys in the published JWKS",
        lambda: kids <= published_kids(),
        timeout=300,
    )
    mark("JWKS published")
    configure_api_client(keycloak)
    set_admin_password(keycloak)
    enrolled = enroll_admin_mfa(keycloak)
    mark(
        "administrator enrolled"
        if enrolled
        else "administrator already able to sign in"
    )
    try:
        wait_until(
            "Hasura to accept an administrator token",
            lambda: hasura_accepts_admin_token(keycloak),
            timeout=90,
        )
    except TimeoutError as error:
        print(f"bootstrap: {error}", flush=True)
        return HASURA_RESTART_NEEDED
    mark("Hasura accepts administrator tokens")
    cli = StepCli()
    try:
        configure_step_cli(cli)
        seed_trustees(cli)
    finally:
        shutil.rmtree(cli.directory)
    mark("Braid trustees registered")
    (OUTPUT / "bootstrap.json").write_text(
        json.dumps({"seconds": timings, "admin_enrolled": enrolled}, indent=2)
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
