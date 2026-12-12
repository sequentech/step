# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Pure helpers of the tally stack cases: the census they import and independent oracles.

Nothing here calls the product. Each oracle restates a published rule from its
specification, not from the code under test, so a case can check the product
against it:

- the ballot box key id is the first 8 bytes of the SHA-256 of the key's Ed25519
  SubjectPublicKeyInfo (RFC 8410), in hex;
- a contest area whose batch holds the ballots of fewer than five voters is refused
  under the refuse batch anonymity policy, with the area's own voter count.
"""

import base64
import hashlib
import json

CENSUS_HEADER = ["username", "area_name", "email", "email_verified", "password",
                 "authorized-election-ids"]  # fmt: skip
VOTE_WEIGHT_COLUMN = "vote-weight"
DELEGATE_COLUMN = "delegate-vote-to"

# RFC 8410 section 4: SEQUENCE { SEQUENCE { OID 1.3.101.112 }, BIT STRING (32 bytes) }.
ED25519_SPKI_PREFIX = bytes.fromhex("302a300506032b6570032100")
KEY_ID_BYTES = 8

# The fewest voters whose ballots a posted batch may hold (the product's documented minimum).
MIN_BATCH_VOTERS = 5


def census_rows(tag, voter_areas, election_external_id, weights=None, delegations=None):
    """The header and rows of the census CSV that `step-cli step import-voters` takes.

    `voter_areas` lists (area, preference) per voter, numbered from 1; a voter who does not
    vote has the preference None. With `weights` (area -> vote weight), every row carries a
    `vote-weight`; areas not named weigh 1. With `delegations` (delegator's number ->
    delegate's number, both of one area), the delegator's row names the delegate's username
    in `delegate-vote-to` (packages/windmill/src/services/users.rs:46,560-593).
    """
    weights = dict(weights or {})
    delegations = {int(k): int(v) for k, v in (delegations or {}).items()}
    for area, weight in weights.items():
        if int(weight) < 1:
            raise ValueError(f"The vote weight of {area} must be a positive whole number")
    count = len(voter_areas)
    for delegator, delegate in delegations.items():
        if delegator == delegate or not (1 <= delegator <= count and 1 <= delegate <= count):
            raise ValueError(f"Voter {delegator} cannot delegate to voter {delegate}")
        if voter_areas[delegator - 1][0] != voter_areas[delegate - 1][0]:
            raise ValueError(f"Voter {delegator} and voter {delegate} are in different areas")
    header = list(CENSUS_HEADER) + ([VOTE_WEIGHT_COLUMN] if weights else [])
    header += [DELEGATE_COLUMN] if delegations else []
    rows = []
    for number, (area, _) in enumerate(voter_areas, start=1):
        username = f"e2e-{tag}-a{number}"
        row = [username, area, f"{username}@example.invalid", "true", username,
               election_external_id]  # fmt: skip
        if weights:
            row.append(str(int(weights.get(area, 1))))
        if delegations:
            row.append(f"e2e-{tag}-a{delegations[number]}" if number in delegations else "")
        rows.append(row)
    return header, rows


USER_PROFILE_PROVIDER = "org.keycloak.userprofile.UserProfileProvider"
USER_PROFILE_CONFIG = "kc.user.profile.config"


def declare_profile_attribute(realm, name):
    """Declare `name` in the event realm's own user profile, viewable and editable by
    administrators only. Import keeps the attributes only the uploaded realm declares
    (packages/windmill/src/services/import/import_election_event.rs:532-600)."""
    components = (realm.get("components") or {}).get(USER_PROFILE_PROVIDER) or []
    if len(components) != 1:
        raise AssertionError(f"The event realm has {len(components)} user profiles, not one")
    config = components[0]["config"][USER_PROFILE_CONFIG]
    profile = json.loads(config[0])
    if not any(attribute.get("name") == name for attribute in profile["attributes"]):
        profile["attributes"].append(dict(
            name=name, displayName=name, validations={}, annotations={},
            permissions={"view": ["admin"], "edit": ["admin"]}, multivalued=False,
        ))  # fmt: skip
    config[0] = json.dumps(profile)


def ballot_box_key_id(public_key):
    """The key id a ballot box key must carry, from its base64 raw Ed25519 public key."""
    raw = base64.b64decode(public_key, validate=True)
    if len(raw) != 32:
        raise AssertionError(f"A ballot box public key has 32 bytes, not {len(raw)}")
    return hashlib.sha256(ED25519_SPKI_PREFIX + raw).digest()[:KEY_ID_BYTES].hex()


def check_ballot_box_key(key):
    """A published ballot box key: present, with the key id its public key gives."""
    if not isinstance(key, dict) or not key.get("public_key") or not key.get("key_id"):
        raise AssertionError(f"Expected a ballot box key with key_id and public_key, got {key!r}")
    expected = ballot_box_key_id(key["public_key"])
    if key["key_id"] != expected:
        raise AssertionError(f"Ballot box key id {key['key_id']!r} does not match its key {expected!r}")


def batch_anonymity_refusal(voters):
    """The texts a refusal of an area whose only batch holds `voters` voters must contain."""
    if not 0 < int(voters) < MIN_BATCH_VOTERS:
        raise ValueError(f"{voters} voters is not below the minimum of {MIN_BATCH_VOTERS}")
    return (
        "under the refuse batch anonymity policy",
        f"batch offset 0 holds the ballots of {int(voters)} voter(s), fewer than {MIN_BATCH_VOTERS}",
    )


def log_refuses_area(logs, area_id, texts):
    """Whether one log line refuses `area_id` with every text of `texts`."""
    for entry in logs or []:
        line = (entry or {}).get("log_text") or ""
        if f"area {area_id} " in line and all(text in line for text in texts):
            return True
    return False


IMPORT_CSV_HEADER = "channel,area_name,contest_external_id,field,candidate_external_id,value"
IMPORT_CHANNELS = ("PAPER", "POSTAL", "IN_PERSON")
PREVIEW_SUCCESS = "Success! Tally sheet import preview:"


def import_csv(channel, area_name, contest_external_id, candidate_votes, ballots):
    """A canonical CSV paper count (packages/windmill/src/services/tally_sheet_import/csv.rs:124)
    of `ballots` valid, unblank ballots carrying `candidate_votes` marks (external id -> marks),
    with no invalid or blank ballot and a census equal to the ballots."""
    if channel not in IMPORT_CHANNELS:
        raise ValueError(f"{channel} is not a paper count channel")
    if int(ballots) < 1:
        raise ValueError("A paper count needs at least one ballot")
    key = f"{channel},{area_name},{contest_external_id}"
    lines = [IMPORT_CSV_HEADER]
    lines += [f"{key},candidate_votes,{candidate},{int(votes)}" for candidate, votes in candidate_votes.items()]
    lines += [f"{key},{field},,0" for field in ("total_blank_votes", "implicit_invalid", "explicit_invalid")]
    lines += [f"{key},{field},,{int(ballots)}" for field in ("total_valid_votes", "total_votes", "census")]
    return "\n".join(lines) + "\n"


def json_after(output, marker):
    """The JSON step-cli prints after one of its success lines (packages/step-cli/src/commands/
    tally_sheet.rs:948-953)."""
    _, found, rest = output.partition(marker)
    if not found:
        raise AssertionError(f"step-cli printed no {marker!r}:\n{output[-800:]}")
    start = rest.find("{")
    if start < 0:
        raise AssertionError(f"step-cli printed no JSON after {marker!r}:\n{output[-800:]}")
    return json.loads(rest[start:])


def preview_from_output(output):
    """The preview JSON step-cli prints after its success line (tally_sheet.rs:411)."""
    return json_after(output, PREVIEW_SUCCESS)


def raw_ed25519_key(text):
    """The raw 32-byte Ed25519 public key in a key file: hex, base64, or a PEM
    SubjectPublicKeyInfo (RFC 8410)."""
    text = text.strip()
    candidates = []
    if "BEGIN PUBLIC KEY" in text:
        body = "".join(line for line in text.splitlines() if not line.startswith("-----"))
        der = base64.b64decode(body)
        if der.startswith(ED25519_SPKI_PREFIX):
            candidates.append(der[len(ED25519_SPKI_PREFIX):])
    else:
        try:
            candidates.append(bytes.fromhex(text))
        except ValueError:
            pass
        try:
            candidates.append(base64.b64decode(text, validate=True))
        except ValueError:
            pass
    for key in candidates:
        if len(key) == 32:
            return key
    raise AssertionError("The key file holds no 32-byte Ed25519 public key")
