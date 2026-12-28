#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""Replace the Keycloak realm keys that came with old sample realm files.

Each of those keys gets a new one of the same kind. The new public keys are in
certs.json, where Hasura reads them, before the old keys are deleted. It can be
stopped and run again at any point, and does nothing when no sample key is left.
"""
import json
import os
import subprocess
import tempfile
import time
from urllib.parse import quote, urlencode
from urllib.request import Request, urlopen

KEYCLOAK_URL = os.environ["KEYCLOAK_URL"]
CERTS = ["--bucket", os.environ["CERTS_BUCKET"], "--key", os.environ["CERTS_KEY"]]
WAIT_SECONDS = 60  # Hasura reads certs.json again after 30 (max-age)
KEY_PROVIDER = "org.keycloak.keys.KeyProvider"
NEW_NAME = "replaces-"
# Windmill gave these new IDs, but kept their secrets, when it made a realm from a
# sample file. So their IDs don't tell whether the secret is a sample one.
SECRET_KEY_PROVIDERS = {"hmac-generated", "aes-generated"}
KEPT_SETTINGS = {"algorithm", "keySize", "secretSize", "active", "enabled"}
SAMPLE_KEY_IDS = set(
    """
    IatIEaMwM8DA2TaVkvDBIqn71CjeF8KxLyUOLnpcEyI
    lEYINSzzCNmODNWD6j-rtIpb_jAPeklCCXp0Pdr8s38
    hv-4NN3uVWovyrPS9qdqU0afTAd-NfftCrInzK4bnKM
    ze3vZrLWkSkySUVsNuhU3t-H2wnMgZNL4cyICR-58YY
    4f316e90-47c5-4a39-be7d-9687ac6ca39a
    4dc9f52f-0dd5-4dc9-8a47-0d57f3be6de3
    cf8c193f-9c76-41c2-a0a9-1c705c7dc407
    30a9e472-d27c-4214-b0e2-36c6426b77af
    f2903ee0-63d6-41a1-9b5b-d17b70346a9e
    52643b9a-4df3-408f-a9b3-506043ef6671
    a58872f7-586c-4c92-b712-51a854b8ecbe
    9a99baa2-3333-427c-9a35-197b75d7782a
    2bbecfcf-cdac-4b4d-b36e-56dbe9e8130f
    24dd58d0-0e2e-43e5-81b1-676488fb80e3
    fe980665-0cbf-457f-893e-25fd0cc24d2d
    36736402-40ea-4976-b0e9-4c79edb84c4b
    2415003f-1be8-4716-9b12-ffdf6014c05f
    96695f19-9df3-43a2-bc98-6822b74ff381
    JrP_96087SH7CEVBKhO2pQBodfxfxvzGdjEW_dpKIPY
    C_gsqDvz-JLkyHMgSwuQKq7McmJ-cNoG1kb7WEAw1AE
    4bba96b4-87c0-4c6c-925c-0479797d440b
    a005f0b8-746d-4526-829d-c0a764f20fdf
    """.split()
)
login = {"token": "", "renew_at": 0.0}


def request(path, data=None, headers=None, method=None):
    """Call Keycloak and return the JSON it answers with, if any."""
    call = Request(KEYCLOAK_URL + path, data, headers or {}, method=method)
    with urlopen(call, timeout=30) as response:
        body = response.read()
    return json.loads(body) if body else None


def admin(path, data=None, method=None):
    """Call the admin API, logging in again before the short-lived token expires."""
    if time.monotonic() > login["renew_at"]:
        form = {
            "grant_type": "password",
            "client_id": "admin-cli",
            "username": os.environ["KEYCLOAK_ADMIN"],
            "password": os.environ["KEYCLOAK_ADMIN_PASSWORD"],
        }
        started = time.monotonic()
        answer = request(
            "/realms/master/protocol/openid-connect/token", urlencode(form).encode()
        )
        login["token"] = answer["access_token"]
        login["renew_at"] = started + answer["expires_in"] / 2
    headers = {
        "Authorization": "Bearer " + login["token"],
        "Content-Type": "application/json",
    }
    body = json.dumps(data).encode() if data else None
    return request("/admin/realms" + path, body, headers, method)


def edit_certs(edit):
    """Apply edit to the keys in certs.json. Return whether that changed them."""
    for _ in range(5):
        with tempfile.NamedTemporaryFile("w+") as file:
            get = ["aws", "s3api", "get-object", *CERTS, file.name]
            etag = json.loads(subprocess.check_output(get))["ETag"]
            keys = json.load(file)["keys"]
            edited = edit(keys)
            if edited == keys:
                return False
            file.seek(0)
            file.truncate()
            json.dump({"keys": edited}, file, indent=2)
            file.flush()
            put = ["aws", "s3api", "put-object", *CERTS, "--body", file.name]
            put += ["--content-type", "application/json"]
            put += ["--cache-control", "max-age=30"]
            # Fails if somebody else, such as Windmill, wrote the file meanwhile.
            put += ["--if-match", etag]
            if subprocess.run(put, stdout=subprocess.DEVNULL).returncode == 0:
                return True
        time.sleep(2)
    raise SystemExit("Could not update certs.json")


def public_keys(path, new_names):
    """Return a realm's public keys once Keycloak lists all the new keys.

    Another Keycloak replica may answer before it knows about them.
    """
    for _ in range(30):
        providers = admin(f"{path}/components?type={KEY_PROVIDER}")
        names = {provider["id"]: provider["name"] for provider in providers}
        keys = admin(path + "/keys")["keys"]
        listed = {names.get(key["providerId"]) for key in keys}
        needed = {
            key["kid"]
            for key in keys
            if key.get("publicKey") and key["status"] != "DISABLED"
        }
        certs = request(f"/realms{path}/protocol/openid-connect/certs")["keys"]
        if new_names <= listed and needed <= {key["kid"] for key in certs}:
            return certs
        time.sleep(2)
    raise SystemExit(f"{path}: Keycloak doesn't list the new keys. Deleted nothing")


def replace_sample_keys():
    """Replace every sample key. Return whether there was anything to do."""
    old_keys = []
    new_certs = []
    for realm in [r["realm"] for r in admin("?briefRepresentation=true")]:
        path = "/" + quote(realm, safe="")
        sample_ids = {
            key["providerId"]
            for key in admin(path + "/keys")["keys"]
            if key.get("kid") in SAMPLE_KEY_IDS
        }
        providers = admin(f"{path}/components?type={KEY_PROVIDER}")
        names = {provider["name"] for provider in providers}
        new_names = {name for name in names if name.startswith(NEW_NAME)}
        if not new_names and not sample_ids:
            continue
        secret_keys = [p for p in providers if p["providerId"] in SECRET_KEY_PROVIDERS]
        # A published secret may have a new ID, so the first run replaces them all.
        # A secret key added after that is somebody's own.
        if sample_ids or not any(p["name"] in new_names for p in secret_keys):
            sample_ids |= {p["id"] for p in secret_keys if p["name"] not in new_names}
        # Left behind by a run that stopped before deleting them.
        sample_ids |= {p["id"] for p in providers if NEW_NAME + p["id"] in new_names}
        new_names |= {NEW_NAME + sample_id for sample_id in sample_ids}
        for old in [p for p in providers if p["id"] in sample_ids]:
            old_keys.append(f"{path}/components/{old['id']}")
            name = NEW_NAME + old["id"]
            if name in names:
                continue
            print(f"{realm}: creating a new {old['providerId']} key", flush=True)
            config = {k: v for k, v in old["config"].items() if k in KEPT_SETTINGS}
            # Lower, so it signs nothing until the old key is deleted.
            priority = int(old["config"].get("priority", ["0"])[0]) - 1
            new = {k: old[k] for k in ("providerId", "providerType", "parentId")}
            new.update(name=name, config={**config, "priority": [str(priority)]})
            admin(path + "/components", new)
        new_certs += public_keys(path, new_names)

    def with_new_certs(keys):
        known = {key["kid"] for key in keys} | SAMPLE_KEY_IDS
        return keys + [key for key in new_certs if key["kid"] not in known]

    # Checked on every run, so it can't finish while a new key is unpublished.
    published = edit_certs(with_new_certs)
    if old_keys:
        print("Published the new public keys", flush=True)
        time.sleep(WAIT_SECONDS)
        while edit_certs(with_new_certs):  # overwritten meanwhile
            time.sleep(WAIT_SECONDS)
        print(f"Deleting {len(old_keys)} sample keys", flush=True)
        for old_key in old_keys:
            admin(old_key, method="DELETE")
    cleaned = edit_certs(lambda ks: [k for k in ks if k["kid"] not in SAMPLE_KEY_IDS])
    return bool(old_keys) or published or cleaned


while replace_sample_keys():
    print("Done, checking again in a minute", flush=True)
    time.sleep(WAIT_SECONDS)
print("No sample keys left")
