# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

"""Synthetic election events and censuses for the journeys and the Robot lanes.

Every event starts from the exported fixture that `step-cli load` imports, so it
carries a real event realm; voters log in with username and password.

`election_event(url, tag)` is the Robot lanes' council event: one election
"City council", one contest "Council seats" electing one of Alice, Bob and
Carol, one area "Council district". `write_census(path, tag, count,
external_id)` writes its census and returns the usernames.

`journeys_event` (or `election_event(..., area_specs=...)`) is the journeys'
event, and `write_census(path, voters, authorization)` its census:

- The main election has areas A and B, each with its own contest, allows one
  revote and has no grace period. Its voters are authorized by the election's
  external ID.
- The grace election has area C, a 15 minute grace period, and no external
  ID, so its voters are authorized by election ID (as `step-cli step
  generate-voters` writes them). Journey 8 exports voters, which needs an
  external ID for every election, so only while it exports does this election
  take its own ID as external ID: authorization keys it by the same value.
"""

import copy
import csv
import json
import uuid
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
TEMPLATE = ROOT / "packages/voting-load/fixtures/election.json"

AREA_NAME = "Council district"

# num_allowed_revotes counts every vote: a first vote and one revote.
MAIN_ALLOWED_VOTES = 2
GRACE_PERIOD_SECONDS = 900


@dataclass(frozen=True)
class Area:
    key: str
    name: str
    election: str  # "main" or "grace"
    contest: str
    candidates: tuple


AREAS = (
    Area("A", "E2E area A", "main", "Contest A", ("Alice", "Bob", "Carol")),
    Area("B", "E2E area B", "main", "Contest B", ("Dave", "Erin")),
    Area("C", "E2E area C", "grace", "Contest C", ("Frank", "Grace")),
)
AREA = {area.key: area for area in AREAS}


def set_name(item, name):
    """Set the display name in every language; entities keep names in presentation."""
    presentation = item.get("presentation") or {}
    i18n = presentation.setdefault("i18n", {})
    for language in i18n.values():
        language["name"] = name
        if language.get("alias") is not None:
            language["alias"] = name
    i18n.setdefault("en", {})["name"] = name
    item["presentation"] = presentation


_name = set_name


def display_name(item):
    """Read the English display name the way `set_name` wrote it."""
    return (
        ((item.get("presentation") or {}).get("i18n") or {}).get("en", {}).get("name")
    )


def _prepare(document, items, voting_portal_url):
    """The simplifications `step-cli load prepare` applies to this fixture.

    The exported template references assets and authenticators of its source event.
    """
    for item in items:
        item["annotations"] = {}
        for key in list(item):
            if key.endswith("_document_id"):
                item[key] = None
    realm = document["keycloak_event_realm"]
    for config in realm.get("authenticatorConfig") or []:
        if "matchAttributes" in config["config"]:
            config["config"]["matchAttributes"] = "username"
    for messages in (realm.get("localizationTexts") or {}).values():
        messages["loginCustomCss"] = ""
    origin = voting_portal_url.rstrip("/")
    (portal,) = [c for c in realm["clients"] if c["clientId"] == "voting-portal"]
    portal.update(
        rootUrl=origin,
        baseUrl=origin,
        redirectUris=[f"{origin}/*"],
        webOrigins=[origin],
    )
    return document


def council_event(voting_portal_url, tag):
    """The Robot lanes' one-contest council election; every other setting is the fixture's."""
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
    return _prepare(document, (event, election, contest, *candidates), voting_portal_url)


def election_event(voting_portal_url, tag, *, area_specs=None):
    """The council event, or with `area_specs` the journeys' event (`journeys_event`)."""
    if area_specs is None:
        return council_event(voting_portal_url, tag)
    return journeys_event(voting_portal_url, tag, area_specs=area_specs)


def journeys_event(voting_portal_url, tag, *, area_specs=AREAS):
    """Return the import document for a fresh event, with the fixture's translations."""
    area_specs = tuple(area_specs)
    event = json.loads(TEMPLATE.read_text())
    main = event["elections"][0]
    template_contest = event["contests"][0]
    template_area = event["areas"][0]
    template_candidate = next(
        c for c in event["candidates"] if c["contest_id"] == template_contest["id"]
    )

    _name(event["election_event"], f"Backend E2E {tag}")
    # These journeys close only the ONLINE channel of elections that also
    # enable kiosk and telephone, and run a tally inside the grace election's
    # 15 minute grace period. Under the Seal at close default (#4445) a seal
    # waits for every enabled channel to close and for the grace period to
    # end, and the tally refuses until each box's seal is on the board. These
    # journeys test the tally, not the seal, so the event says it doesn't seal.
    event["election_event"]["presentation"]["ballot_box_seal_policy"] = "do-not-seal"
    grace = copy.deepcopy(main)
    grace["id"] = str(uuid.uuid4())
    elections = {"main": main, "grace": grace}
    _name(main, "E2E main election")
    main["external_id"] = f"e2e-main-{tag}"
    main["num_allowed_revotes"] = MAIN_ALLOWED_VOTES
    main["presentation"]["grace_period_policy"] = "no-grace-period"
    main["presentation"]["grace_period_secs"] = 0
    _name(grace, "E2E grace election")
    grace["external_id"] = None
    grace["num_allowed_revotes"] = MAIN_ALLOWED_VOTES
    grace["presentation"]["grace_period_policy"] = "grace-period-without-alert"
    grace["presentation"]["grace_period_secs"] = GRACE_PERIOD_SECONDS

    areas, contests, candidates, links = [], [], [], []
    for spec in area_specs:
        area = copy.deepcopy(template_area)
        area.update(id=str(uuid.uuid4()), name=spec.name)
        contest = copy.deepcopy(template_contest)
        contest.update(
            id=str(uuid.uuid4()),
            election_id=elections[spec.election]["id"],
            min_votes=1,
            max_votes=1,
            winning_candidates_num=1,
        )
        _name(contest, spec.contest)
        for candidate_name in spec.candidates:
            candidate = copy.deepcopy(template_candidate)
            candidate.update(id=str(uuid.uuid4()), contest_id=contest["id"])
            _name(candidate, candidate_name)
            candidates.append(candidate)
        areas.append(area)
        contests.append(contest)
        links.append(
            {
                "id": str(uuid.uuid4()),
                "area_id": area["id"],
                "contest_id": contest["id"],
            }
        )

    event.update(
        elections=[
            elections[key] for key in dict.fromkeys(s.election for s in area_specs)
        ],
        areas=areas,
        contests=contests,
        candidates=candidates,
        area_contests=links,
    )

    return _prepare(
        event,
        [event["election_event"], *event["elections"], *contests, *candidates],
        voting_portal_url,
    )


def dangling_contest_link(document):
    """A copy whose last area-contest link names a contest missing from the bundle."""
    broken = copy.deepcopy(document)
    _name(
        broken["election_event"], display_name(broken["election_event"]) + " (invalid)"
    )
    broken["area_contests"][-1]["contest_id"] = str(uuid.uuid4())
    return broken


@dataclass
class Voter:
    username: str
    area: str
    tokens: dict = None


def census(tag, counts):
    """Voters per area key, e.g. {"A": 4} -> e2e-<tag>-a1 .. a4."""
    return [
        Voter(f"e2e-{tag}-{key.lower()}{index}", key)
        for key, count in counts.items()
        for index in range(1, count + 1)
    ]


def write_census(path, voters, authorization, election_external_id=None, *, weights=None):
    """Write the voter CSV `step-cli step import-voters` takes.

    Journeys form: `voters` from `census`, `authorization` mapping an area key to its
    `authorized-election-ids` value. Council form, as the Robot lanes call it:
    `write_census(path, tag, count, election_external_id)` enrolls `count` voters of
    the council district, authorized for `election_external_id` (several ids joined
    by "|"), and returns their usernames.
    """
    if isinstance(voters, str):
        tag, count = voters, int(authorization)
        usernames = [f"e2e-{tag}-a{i}" for i in range(1, count + 1)]
        _write_rows(
            path,
            [(name, AREA_NAME, election_external_id) for name in usernames],
            None,
        )
        return usernames
    if election_external_id is not None:
        raise TypeError("The journeys census takes an authorization map only")
    _write_rows(
        path,
        [
            (voter.username, AREA[voter.area].name, authorization[voter.area])
            for voter in voters
        ],
        None if weights is None else [weights[voter.username] for voter in voters],
    )


def _write_rows(path, rows, weights):
    with Path(path).open("w", newline="") as handle:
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
            + (["vote-weight"] if weights is not None else [])
        )
        for index, (username, area_name, authorized) in enumerate(rows):
            writer.writerow(
                [
                    username,
                    area_name,
                    f"{username}@example.invalid",
                    "true",
                    username,
                    authorized,
                ]
                + ([weights[index]] if weights is not None else [])
            )
