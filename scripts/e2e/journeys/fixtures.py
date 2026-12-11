# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

"""Build a one-contest council election from the release's voting-load fixture."""

import copy
import csv
import json
import uuid
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
TEMPLATE = ROOT / "packages/voting-load/fixtures/election.json"
AREA_NAME = "Council district"


def set_name(item, name):
    presentation = item.setdefault("presentation", {})
    translations = presentation.setdefault("i18n", {})
    translations.setdefault("en", {})
    for language in translations.values():
        language["name"] = name
        if language.get("alias") is not None:
            language["alias"] = name


def display_name(item):
    return item["presentation"]["i18n"]["en"]["name"]


def election_event(voting_portal_url, tag):
    document = json.loads(TEMPLATE.read_text())
    event = document["election_event"]
    (election,) = document["elections"]
    (contest,) = document["contests"]
    (area,) = document["areas"]
    set_name(event, f"Council election {tag}")
    set_name(election, "City council")
    set_name(contest, "Council seats")
    area["name"] = AREA_NAME
    election["external_id"] = f"council-{tag}"
    election["presentation"].update(
        grace_period_policy="no-grace-period", grace_period_secs=0
    )
    candidate_template = document["candidates"][0]
    candidates = []
    for name in ("Alice", "Bob", "Carol"):
        candidate = copy.deepcopy(candidate_template)
        candidate["id"] = str(uuid.uuid4())
        candidate["contest_id"] = contest["id"]
        set_name(candidate, name)
        candidates.append(candidate)
    document["candidates"] = candidates

    # The exported template references assets that belong to its source event.
    for item in (event, election, contest, *candidates):
        item["annotations"] = {}
        for field in item:
            if field.endswith("_document_id"):
                item[field] = None
    realm = document["keycloak_event_realm"]
    for authenticator in realm.get("authenticatorConfig") or []:
        config = authenticator["config"]
        if "matchAttributes" in config:
            config["matchAttributes"] = "username"
    for translations in (realm.get("localizationTexts") or {}).values():
        translations["loginCustomCss"] = ""
    origin = voting_portal_url.rstrip("/")
    (portal,) = [c for c in realm["clients"] if c["clientId"] == "voting-portal"]
    portal.update(
        rootUrl=origin,
        baseUrl=origin,
        redirectUris=[f"{origin}/*"],
        webOrigins=[origin],
    )
    return document


def write_census(path, tag, count, election_external_id):
    usernames = [f"e2e-{tag}-a{i}" for i in range(1, count + 1)]
    with path.open("w", newline="") as handle:
        writer = csv.writer(handle)
        writer.writerow(
            [
                "username",
                "area_name",
                "email",
                "email_verified",
                "password",
                "authorized-election-ids",
            ]
        )
        for username in usernames:
            writer.writerow(
                [
                    username,
                    AREA_NAME,
                    f"{username}@example.invalid",
                    "true",
                    username,
                    election_external_id,
                ]
            )
    return usernames
