# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Refuse to publish a results directory that holds credentials or tokens.

Scans the files CI uploads (Robot outputs, screenshots, coverage reports,
service lists, bootstrap timings): text for the stack's configured secret
values, token shapes and auditable-ballot openings, every file name for
auditable-ballot downloads, PEM private keys. Robot's log.html and report.html compress their text, so their
source, output.xml, is what is checked. Exit 1 names each file and finding,
never the secret itself. --redact-diagnostics first reduces services.txt and
down.log to their Compose status lines.

A configured value of at least eight characters is refused anywhere, unless it
is also a Compose service name (TRUSTEE1_PASSWORD is "trustee1"): such values,
and shorter ones such as the admin test password, are ordinary words in reports
and are refused where credentials go: after a password, secret or token key or
flag, in a Keycloak credential, in URL user information (also percent-encoded) or
curl's -u, and in an Authorization header, also inside escaped JSON.
A longer public field name or Rust path containing the development database
name is distinguished from a bare credential of the same name.
"""

import base64
import binascii
import html
import io
import re
import sys
import tarfile
import urllib.parse
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[5]
ENV_FILE = ROOT / ".devcontainer/.env.development"
SECRET_NAME = re.compile(r"(PASSWORD|SECRET|TOKEN|ACCESS_KEY|API_KEY|PRIVATE_KEY|SALT|DATABASE_URL)")
PATTERNS = {
    "JSON web token": re.compile(r"eyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]+"),
    "bearer authorization": re.compile(r"Bearer\s+[A-Za-z0-9._~+/-]{20,}"),
    "token response": re.compile(r'"(access_token|refresh_token|id_token)"\s*:\s*"'),
    "Hasura admin secret header": re.compile(r"x-hasura-admin-secret\s*[\"':=]", re.I),
    "session cookie": re.compile(r"(KEYCLOAK_SESSION|KEYCLOAK_IDENTITY|AUTH_SESSION_ID)=[^;\s]{8,}"),
    # Native trustees and signing keys on OVCS are PEM files; no report may carry one.
    "private key": re.compile(r"-----BEGIN (?:[A-Z0-9]+ )*PRIVATE KEY-----"),
}
# A downloaded auditable ballot (sequent-core AuditableBallot) opens its choices.
BALLOT_OPENING = [re.compile(r'"issue_date"\s*:'), re.compile(r'"ballot_hash"\s*:'), re.compile(r'"config"\s*:')]
RANDOMNESS = re.compile(r'"randomness"\s*:')
OPENING_NAME = re.compile(r"auditable[-_ ]?ballot|ballot[-_ ]?opening", re.I)
TEXT = {".xml", ".json", ".md", ".txt", ".log", ".csv", ".yml", ".yaml", ".html"}
# Evidence carries exports: their members are read like files, and a database's text as it is stored.
DATABASES = {".db", ".sqlite"}
ARCHIVE_DEPTH = 3
MEMBER_LIMIT = 64 * 1024 * 1024
# The election event export carries the bulletin boards' private signing keys under this name.
KEY_MATERIAL_NAME = re.compile(r"protocol[-_ ]?manager[-_ ]?keys", re.I)
MINIMUM_SECRET = 8
MINIMUM_POSITIONED_SECRET = 4
COMPOSE_FILES = ROOT / ".devcontainer"
SERVICE_NAME = re.compile(r"^  ([a-z0-9][a-z0-9_.-]*):\s*$", re.MULTILINE)
CREDENTIAL_KEY = r"(?i:password|passwd|pwd|secret|token|credential|api[_-]?key)"
CREDENTIAL_POSITIONS = (
    CREDENTIAL_KEY + r"[\w.-]{0,40}[\"']?(?:\s{0,3}[:=]\s{0,3}|\s{1,3})[\"']?(?P<value>%s)(?![\w-])",
    r"--?[\w-]{0,40}" + CREDENTIAL_KEY + r"[\w-]{0,20}\s{1,3}[\"']?(?P<value>%s)(?![\w-])",
    r"://[^\s/@:]{0,200}:(?P<value>%s)@",
    r"(?i:authorization)[\"']?\s{0,3}[:=]\s{0,3}[\"']?(?i:basic\s+|bearer\s+|token\s+)?(?P<value>%s)(?![\w-])",
    r"(?<![A-Za-z])(?i:pass|pw)[\w.-]{0,20}[\"']?\s{0,3}[:=]\s{0,3}[\"']?(?P<value>%s)(?![\w-])",
    r"(?:\s-u|--user)[\s=]{1,3}[\"']?[^\s:\"']{0,100}:(?P<value>%s)(?![\w-])",
    r"\"type\"\s{0,3}:\s{0,3}\"(?i:password)\"[^{}]{0,300}?\"value\"\s{0,3}:\s{0,3}\"(?P<value>%s)\"",
    r"\"value\"\s{0,3}:\s{0,3}\"(?P<value>%s)\"[^{}]{0,300}?\"type\"\s{0,3}:\s{0,3}\"(?i:password)\"",
)
BASIC_CREDENTIALS = re.compile(r"\bbasic\s+([A-Za-z0-9+/]{4,400}={0,2})", re.I)
# Service diagnostics run.sh writes, line by line in a fixed grammar. Lines outside it are
# dropped before upload. Their identifier field is a Compose service or container name, and
# some development credential values equal service names (TRUSTEE1_PASSWORD is "trustee1"),
# so only that field is left out of the value check.
DIAGNOSTICS = {
    "services.txt": re.compile(
        r"^(?P<id>[a-z0-9][a-z0-9_.-]*) (?:running|exited|created|restarting|paused|dead|removing)"
        r" (?:healthy|unhealthy|starting)? ?-?\d+$"
    ),
    "down.log": re.compile(
        r"^ *(?:Container|Network|Volume) (?P<id>[A-Za-z0-9_.-]+) +"
        r"(?:Stopping|Stopped|Removing|Removed|Killing|Killed|Creating|Created|Started|Starting)$"
    ),
}
DROPPED = "[line dropped: not a Compose status line]"


def redact_diagnostics(directory):
    """Keep only grammar lines in the service diagnostics under a directory."""
    for name, grammar in DIAGNOSTICS.items():
        for path in Path(directory).rglob(name):
            lines = path.read_text(errors="replace").splitlines()
            path.write_text("\n".join(line if grammar.match(line) else DROPPED for line in lines) + "\n")


def checked_text(path, text):
    grammar = DIAGNOSTICS.get(path.name)
    if grammar is None:
        return text
    kept = []
    for line in text.splitlines():
        match = grammar.match(line)
        kept.append(line[: match.start("id")] + line[match.end("id") :] if match else line)
    return "\n".join(kept)


def configured_secrets(path=ENV_FILE):
    secrets = {}
    for line in path.read_text().splitlines():
        name, separator, value = line.partition("=")
        if line.startswith("#") or not separator or not SECRET_NAME.search(name):
            continue
        value = value.strip().strip("'\"")
        if len(value) >= MINIMUM_POSITIONED_SECRET:
            secrets[value] = " or ".join(filter(None, (secrets.get(value), name.strip())))
    return secrets


def service_names(directory=COMPOSE_FILES):
    names = set()
    for compose in Path(directory).glob("docker-compose*.yml"):
        text = compose.read_text()
        start = re.search(r"^services:\s*$", text, re.MULTILINE)
        if start:
            names.update(SERVICE_NAME.findall(text[start.end() :].split("\nvolumes:")[0]))
    return names


def split_secrets(secrets, services):
    """Values refused anywhere, and values refused only where credentials go."""
    anywhere = {v: n for v, n in secrets.items() if len(v) >= MINIMUM_SECRET and v not in services}
    return anywhere, secrets


def positioned(text, secrets):
    if not secrets:
        return set()
    names = set()
    values = "|".join(re.escape(value) for value in sorted(secrets, key=len, reverse=True))
    text = html.unescape(text)
    # JSON logged inside a string escapes its quotes; URL user information may be percent-encoded.
    readings = {text, text.replace('\\"', '"'), urllib.parse.unquote(text)}
    for position in CREDENTIAL_POSITIONS:
        for reading in readings:
            names.update(secrets[match.group("value")] for match in re.finditer(position % values, reading))
    for match in BASIC_CREDENTIALS.finditer(text):
        try:
            decoded = base64.b64decode(match.group(1), validate=True).decode("utf-8", "replace")
        except (binascii.Error, ValueError):
            continue
        _, separator, password = decoded.partition(":")
        if separator and password in secrets:
            names.add(secrets[password])
    return names


# OVCS uses the development database name as its local password too. The field
# and paths below appear in the reviewed coverage index and Robot documentation.
# Do not whitelist the database name, or exempt other credentials in those strings.
SIGNER_POLICY = "electoral_log_signer_policy"
PUBLIC_LOG_REFERENCES = re.compile(
    rf"(?<![\w-])(?:{SIGNER_POLICY}|services/electoral_log_(?:board|signers)\.rs|"
    r"routes/voter_electoral_log\.rs)(?![\w-])"
)


def contains_secret(text, value, name):
    if value not in text:
        return False
    if name == "ELECTORAL_LOG_PG_PASSWORD" and value == SIGNER_POLICY.removesuffix("_signer_policy"):
        return value in PUBLIC_LOG_REFERENCES.sub(" ", text)
    return True


def archive_members(name, data):
    """(name, bytes) of a zip or tar archive's files, or None when the bytes are neither."""
    if zipfile.is_zipfile(io.BytesIO(data)):
        with zipfile.ZipFile(io.BytesIO(data)) as archive:
            return [(info.filename, archive.read(info)) for info in archive.infolist()
                    if not info.is_dir() and info.file_size <= MEMBER_LIMIT]
    try:
        with tarfile.open(fileobj=io.BytesIO(data)) as archive:
            return [(member.name, archive.extractfile(member).read()) for member in archive.getmembers()
                    if member.isfile() and member.size <= MEMBER_LIMIT]
    except (tarfile.TarError, EOFError, OSError):
        return None


def documents(name, data, depth=0):
    """(where, text or None) for a file and, inside archives, for each member it holds."""
    yield name, None
    lower = name.lower()
    suffix = Path(lower).suffix
    if suffix in TEXT or suffix in DATABASES:
        yield name, data.decode("utf-8", errors="replace")
        return
    if depth < ARCHIVE_DEPTH and (suffix in {".zip", ".tar", ".tgz", ".gz"} or lower.endswith(".tar.gz")):
        for member, content in archive_members(name, data) or []:
            yield from documents(f"{name}!{member}", content, depth + 1)


def findings(directory, secrets, services=frozenset()):
    for path in sorted(Path(directory).rglob("*")):
        if not path.is_file():
            continue
        suffix = path.suffix.lower()
        if suffix not in TEXT | DATABASES | {".zip", ".tar", ".tgz", ".gz"}:
            if OPENING_NAME.search(path.name):
                yield path, "file named like an auditable ballot"
            if KEY_MATERIAL_NAME.search(path.name):
                yield path, "file named like the bulletin boards' signing keys"
            continue
        for where, text in documents(str(path), path.read_bytes()):
            shown = Path(where) if where == str(path) else where
            member = where.rsplit("!", 1)[-1]
            if text is None:
                if OPENING_NAME.search(Path(member).name):
                    yield shown, "file named like an auditable ballot"
                if KEY_MATERIAL_NAME.search(Path(member).name):
                    yield shown, "file named like the bulletin boards' signing keys"
                continue
            yield from text_findings(shown, Path(member), text, secrets, services)


def text_findings(where, source, text, secrets, services):
    """What `text` (from the file or archive member `source`) must not carry."""
    anywhere, everywhere_positioned = split_secrets(secrets, services)
    if all(pattern.search(text) for pattern in BALLOT_OPENING):
        yield where, "auditable ballot"
    if RANDOMNESS.search(text):
        yield where, "ballot encryption randomness"
    values_text = checked_text(source, text)
    found = {name for value, name in anywhere.items() if contains_secret(values_text, value, name)}
    for name in sorted(found):
        yield where, f"value of {name}"
    for name in sorted(positioned(text, everywhere_positioned) - found):
        yield where, f"value of {name} where a credential goes"
    for description, pattern in PATTERNS.items():
        if pattern.search(text):
            yield where, description


def main(arguments):
    redact = arguments[:1] == ["--redact-diagnostics"]
    arguments = arguments[1:] if redact else arguments
    if not arguments:
        print("usage: scan_artifacts.py [--redact-diagnostics] DIRECTORY...", file=sys.stderr)
        return 2
    if redact:
        for directory in arguments:
            redact_diagnostics(directory)
    secrets = configured_secrets()
    services = service_names()
    found = [item for directory in arguments for item in findings(directory, secrets, services)]
    for path, description in found:
        print(f"Refusing to publish {path}: it contains a {description}", file=sys.stderr)
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
