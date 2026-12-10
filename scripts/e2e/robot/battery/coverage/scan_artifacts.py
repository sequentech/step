# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Refuse to publish a results directory that holds credentials or tokens.

Scans the files CI uploads (Robot outputs, screenshots, coverage reports,
service lists, bootstrap timings): text for the stack's configured secret
values, token shapes and auditable-ballot openings, every file name for
auditable-ballot downloads. Robot's log.html and report.html compress their text, so their
source, output.xml, is what is checked. Exit 1 names each file and finding,
never the secret itself.
"""

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[5]
ENV_FILE = ROOT / ".devcontainer/.env.development"
SECRET_NAME = re.compile(r"(PASSWORD|SECRET|TOKEN|ACCESS_KEY|DATABASE_URL)")
PATTERNS = {
    "JSON web token": re.compile(r"eyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]+"),
    "bearer authorization": re.compile(r"Bearer\s+[A-Za-z0-9._~+/-]{20,}"),
    "token response": re.compile(r'"(access_token|refresh_token|id_token)"\s*:\s*"'),
    "Hasura admin secret header": re.compile(r"x-hasura-admin-secret\s*[\"':=]", re.I),
    "session cookie": re.compile(r"(KEYCLOAK_SESSION|KEYCLOAK_IDENTITY|AUTH_SESSION_ID)=[^;\s]{8,}"),
}
# A downloaded auditable ballot (sequent-core AuditableBallot) opens its choices.
BALLOT_OPENING = [re.compile(r'"issue_date"\s*:'), re.compile(r'"ballot_hash"\s*:'), re.compile(r'"config"\s*:')]
RANDOMNESS = re.compile(r'"randomness"\s*:')
OPENING_NAME = re.compile(r"auditable[-_ ]?ballot|ballot[-_ ]?opening", re.I)
TEXT = {".xml", ".json", ".md", ".txt", ".log", ".csv", ".yml", ".yaml", ".html"}
MINIMUM_SECRET = 8


def configured_secrets(path=ENV_FILE):
    secrets = {}
    for line in path.read_text().splitlines():
        name, separator, value = line.partition("=")
        if line.startswith("#") or not separator or not SECRET_NAME.search(name):
            continue
        value = value.strip().strip("'\"")
        if len(value) >= MINIMUM_SECRET:
            secrets[value] = name.strip()
    return secrets


def findings(directory, secrets):
    for path in sorted(Path(directory).rglob("*")):
        if not path.is_file():
            continue
        if OPENING_NAME.search(path.name):
            yield path, "file named like an auditable ballot"
        if path.suffix.lower() not in TEXT:
            continue
        text = path.read_text(errors="replace")
        if all(pattern.search(text) for pattern in BALLOT_OPENING):
            yield path, "auditable ballot"
        if RANDOMNESS.search(text):
            yield path, "ballot encryption randomness"
        for value, name in secrets.items():
            if value in text:
                yield path, f"value of {name}"
        for description, pattern in PATTERNS.items():
            if pattern.search(text):
                yield path, description


def main(arguments):
    if not arguments:
        print("usage: scan_artifacts.py DIRECTORY...", file=sys.stderr)
        return 2
    secrets = configured_secrets()
    found = [item for directory in arguments for item in findings(directory, secrets)]
    for path, description in found:
        print(f"Refusing to publish {path}: it contains a {description}", file=sys.stderr)
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
