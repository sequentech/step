# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Downloadable evidence and portal-view data of a battery case, for the Election Test Explorer.

Contract v1, sections 1-3. With STEP_E2E_EVIDENCE_DIR set, the end-test listener of every
library that holds a case's election event (BatteryElection and the libraries that subclass
it, EventContracts' configured events, PluralityElection) calls capture_test(). A case that
failed, or the first case of its suite file that has an event and passed, gets
`$STEP_E2E_EVIDENCE_DIR/<test id>/` with the files below and `evidence.json`, written last.
The first listener to create that directory captures; any other listener of the same case
finds it and stops. The first passing case of a suite file claims
`.story-samples/<digest of the suite file>` in the same root.

Capture never raises, never changes the case's result, keeps to CAPTURE_SECONDS in total and
records its own errors in the manifest's `problems`. It reads the stack as step-cli and the
admin portal do, the same way on both products: the columns of each table come from Hasura's
own schema, so a column one product lacks is simply absent.

- election-event-export.zip: harvest's export_election_event, the mutation step-cli
  export-election-event sends (no voters, no encrypted parts), its task polled in
  sequent_backend_tasks_execution, the document fetched with fetchDocument, and the
  protocol manager signing keys taken out of the zip.
- tally-results.tar (velvet's plain tar; .tar.gz if it is gzip data), .db, .xlsx and
  results-report.html, .pdf, .json: the newest tally's
  documents: the results event's archive (what step-cli download-tally-results fetches) and
  reports, and the execution's results database and spreadsheet, each fetched with
  fetchDocument and the event (release 10.1 keys event documents by their event).
- electoral-log.json: every entry harvest's listElectoralLog lists for the event.
- event-logs.json: the event's sequent_backend_tasks_execution rows with their logs.
- admin-event.json, admin-tally.json: the views of contract section 3, with the column names
  of the sequent_backend_* tables.
- voter-preview.json: a complete `show` message of the voter-preview embed (protocol
  sequent.voter-preview, version 2): the publication preview document windmill's
  prepare_publication_preview builds, from the newest published ballot styles of one area,
  plus the event's languages.

Tokens, passwords, keys and Datafix annotations are removed from every JSON file.
"""

import hashlib
import io
import json
import os
import re
import time
import zipfile
from pathlib import Path

from scripts.e2e.journeys import diagnostics
from scripts.e2e.robot.battery.common.product import product

ROOT_VARIABLE = "STEP_E2E_EVIDENCE_DIR"
MANIFEST = "evidence.json"
SAMPLES = ".story-samples"
VERSION = 1
CAPTURE_SECONDS = 60
REQUEST_SECONDS = 30
EXPORT_POLL_SECONDS = 2
# The contract's limits (25 MB a file, 60 MB a case), counted in decimal megabytes.
FILE_LIMIT = 25_000_000
TEST_LIMIT = 60_000_000
LOG_PAGE = 500
LOG_LIMIT = 20_000
PROBLEM_LENGTH = 300
NAME = re.compile(r"^[A-Za-z0-9._-]{1,120}$")
GZIP = b"\x1f\x8b"
# Export members that hold private keys: windmill's protocol manager signing keys.
SECRET_MEMBER = re.compile(r"(^|/)export_protocol_manager_keys[^/]*$")

# Roles of the administrator's token, accepted for these actions on both products
# (hasura/metadata/actions.yaml).
LOG_ROLE = "admin-user"
DOCUMENT_ROLE = "document-download"
EXPORT_ROLE = "election-event-read"

EVENT_TABLES = (
    ("elections", "sequent_backend_election"),
    ("contests", "sequent_backend_contest"),
    ("candidates", "sequent_backend_candidate"),
    ("areas", "sequent_backend_area"),
    ("areaContests", "sequent_backend_area_contest"),
)
RESULT_TABLES = (
    ("elections", "sequent_backend_results_election"),
    ("contests", "sequent_backend_results_contest"),
    ("candidates", "sequent_backend_results_contest_candidate"),
    ("areas", "sequent_backend_results_election_area"),
    ("areaContests", "sequent_backend_results_area_contest"),
    ("areaCandidates", "sequent_backend_results_area_contest_candidate"),
)
LOG_ROW = "ElectoralLogRow"
TYPES = (
    "sequent_backend_election_event",
    *(table for _, table in EVENT_TABLES),
    "sequent_backend_tally_session",
    "sequent_backend_tally_session_execution",
    *(table for _, table in RESULT_TABLES),
    "sequent_backend_tasks_execution",
    LOG_ROW,
)
# Results event documents (sequent-core ResultDocuments) and execution documents
# (TallySessionDocuments): (owner, key, file, kind, label, media type).
TALLY_DOCUMENTS = (
    ("results", "tar_gz", "tally-results.tar.gz", "tally-export", "Tally results archive", "application/gzip"),
    ("execution", "sqlite", "tally-results.db", "tally-export", "Tally results database", "application/vnd.sqlite3"),
    ("results", "html", "results-report.html", "report", "Results report", "text/html"),
    ("results", "pdf", "results-report.pdf", "report", "Results report (PDF)", "application/pdf"),
    ("results", "json", "results-report.json", "report", "Results report (JSON)", "application/json"),
    ("execution", "xlsx", "tally-results.xlsx", "tally-export", "Tally results spreadsheet",
     "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"),
)  # fmt: skip
# What step-cli export-election-event sends by default, with the publications and scheduled
# events: nothing that needs encryption or holds voters.
EXPORT_OPTIONS = {
    "is_encrypted": False,
    "encrypt_with_password": False,
    "include_voters": False,
    "activity_logs": False,
    "bulletin_board": False,
    "publications": True,
    "s3_files": False,
    "scheduled_events": True,
    "reports": False,
    "applications": False,
    "tally": False,
    "include_certificates": False,
}
EXPORT = """mutation ($event: String, $options: ExportOptions) {
  export_election_event(election_event_id: $event, export_configurations: $options) {
    document_id task_execution { id }
  }
}"""
TASK_STATUS = """query ($id: uuid!) {
  rows: sequent_backend_tasks_execution(where: {id: {_eq: $id}}) { execution_status logs }
}"""
FETCH_DOCUMENT = """query ($event: String, $document: String!) {
  fetchDocument(election_event_id: $event, document_id: $document) { url }
}"""
PUBLICATION = """query ($event: uuid!) {
  rows: sequent_backend_ballot_publication(where: {election_event_id: {_eq: $event},
    is_generated: {_eq: true}, published_at: {_is_null: false}, deleted_at: {_is_null: true}},
    order_by: {published_at: desc}, limit: 1) { id election_ids }
}"""
STYLES = """query ($event: uuid!, $publication: uuid!) {
  rows: sequent_backend_ballot_style(where: {election_event_id: {_eq: $event},
    ballot_publication_id: {_eq: $publication}, deleted_at: {_is_null: true}}) {
    election_id area_id ballot_eml
  }
}"""
RESULTS_EVENT = """query ($id: uuid!) {
  rows: sequent_backend_results_event(where: {id: {_eq: $id}}) { documents }
}"""

SECRET_KEY = re.compile(r"(?i)password|passwd|psw|secret|token|credential|private_?key|api_?key|salt")
PRIVATE_KEY = re.compile(
    r"-----BEGIN (?:[A-Z0-9]+ )*PRIVATE KEY-----.*?(?:-----END (?:[A-Z0-9]+ )*PRIVATE KEY-----|\Z)", re.S
)
REDACTED = "<redacted>"
# Keys whose entries leave the evidence: Datafix credentials (windmill
# services/external/utils.rs) and ballot encryption randomness.
DROPPED_PREFIX = "datafix:"
DROPPED_KEYS = ("randomness",)


class CaptureError(Exception):
    """What one capture step could not do; it becomes a problem of the manifest."""


def sanitize(value):
    """`value` without credentials: secret-named keys masked, Datafix annotations, randomness
    and private keys removed, tokens and the environment's credential values redacted."""
    if isinstance(value, dict):
        kept = {}
        for key, item in value.items():
            if key.startswith(DROPPED_PREFIX) or key in DROPPED_KEYS:
                continue
            if SECRET_KEY.search(key) and item not in (None, "", [], {}) and not isinstance(item, bool):
                kept[key] = REDACTED
            else:
                kept[key] = sanitize(item)
        return kept
    if isinstance(value, list):
        return [sanitize(item) for item in value]
    if isinstance(value, str):
        return PRIVATE_KEY.sub(REDACTED, diagnostics.redact(value))
    return value


def dumps(value):
    return (json.dumps(sanitize(value), indent=2, ensure_ascii=False) + "\n").encode()


def evidence_root(environ=None):
    """The evidence root of this lane, or None when capture is off."""
    value = (os.environ if environ is None else environ).get(ROOT_VARIABLE, "").strip()
    return Path(value) if value else None


def claim(root, test_id, source, status):
    """The reason to capture this case (contract section 2), or None.

    Claims the case's directory, and for a passing case its suite file's story sample, so
    a second listener of the same case, or a later case of the same file, captures nothing.
    """
    if status not in ("PASS", "FAIL") or not NAME.match(test_id or ""):
        return None
    root = Path(root)
    directory = root / test_id
    if directory.exists():
        return None
    if status == "PASS":
        samples = root / SAMPLES
        samples.mkdir(parents=True, exist_ok=True)
        marker = samples / hashlib.sha256(str(source).encode()).hexdigest()[:32]
        try:
            descriptor = os.open(marker, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o644)
        except FileExistsError:
            return None
        with os.fdopen(descriptor, "w") as file:
            file.write(f"{source}\n{test_id}\n")
    try:
        directory.mkdir(parents=True)
    except FileExistsError:
        return None
    return "failed" if status == "FAIL" else "story-sample"


class Capture:
    """The files, views and problems of one case's evidence, within its time and size budget."""

    def __init__(self, directory, services, budget=CAPTURE_SECONDS):
        self.directory = Path(directory)
        self.services = services
        self.budget = budget
        self.deadline = services.now() + budget
        self.files, self.views, self.problems = [], [], []
        self.total = 0
        self.test_limit = TEST_LIMIT

    def remaining(self):
        return self.deadline - self.services.now()

    def step(self, label, action):
        """`action()`, or None with a problem when it fails or the budget is spent."""
        if self.remaining() <= 0:
            self.problems.append(f"{label}: skipped, the capture used up its {self.budget} s")
            return None
        try:
            return action()
        except Exception as error:  # noqa: BLE001 - a capture error never fails the case
            self.problem(label, error)
            return None

    def problem(self, label, error):
        text = str(error) if isinstance(error, CaptureError) else f"{type(error).__name__}: {error}"
        text = " ".join(diagnostics.redact(text).split())
        self.problems.append(f"{label}: {text[:PROBLEM_LENGTH]}")

    def write(self, name, data, label):
        if not NAME.match(name):
            raise CaptureError(f"unusable file name {name!r}")
        size = len(data)
        if size > FILE_LIMIT:
            self.problems.append(
                f"{label}: {name} has {size} bytes, more than a file may have ({FILE_LIMIT}); left out"
            )
            return False
        if self.total + size > self.test_limit:
            self.problems.append(
                f"{label}: {name} has {size} bytes, more than the case's evidence may still hold "
                f"({self.test_limit} in all); left out"
            )
            return False
        (self.directory / name).write_bytes(data)
        self.total += size
        return True

    def add_file(self, name, kind, label, media_type, data):
        if self.write(name, data, label):
            self.files.append({"file": name, "kind": kind, "label": label, "mediaType": media_type})

    def add_view(self, kind, label, name, value):
        if self.write(name, dumps(value), label):
            self.views.append({"kind": kind, "label": label, "file": name})

    def finish(self, test_id, name, reason, event, product_name):
        manifest = {
            "version": VERSION,
            "test": test_id,
            "name": name,
            "reason": reason,
            "product": product_name,
            "electionEventId": event,
            "files": self.files,
            "views": self.views,
            "problems": self.problems,
        }
        partial = self.directory / f"{MANIFEST}.tmp"
        partial.write_text(json.dumps(manifest, indent=2, ensure_ascii=False) + "\n")
        os.replace(partial, self.directory / MANIFEST)
        return manifest


class Budgeted:
    """The services of a capture, refusing every request once its time is spent."""

    def __init__(self, capture, services):
        self.capture, self.services = capture, services

    def _check(self):
        if self.capture.remaining() <= 0:
            raise CaptureError(f"the capture used up its {self.capture.budget} s")

    def now(self):
        return self.services.now()

    def sleep(self, seconds):
        self.services.sleep(seconds)

    def admin(self, query, variables):
        self._check()
        return self.services.admin(query, variables)

    def as_admin_user(self, role, query, variables):
        self._check()
        return self.services.as_admin_user(role, query, variables)

    def download(self, url):
        self._check()
        return self.services.download(url)


class StackServices:
    """The stack as the capture reads it: Hasura as administrator (secret), Hasura with the
    administrator's token (the API key client's, as step-cli), and downloads; every request
    gives up at the capture's deadline."""

    def __init__(self, budget=CAPTURE_SECONDS):
        from scripts.e2e.journeys import client

        self.client = client
        self.deadline = self.now() + budget
        self.token = None

    def now(self):
        return time.monotonic()

    def sleep(self, seconds):
        time.sleep(seconds)

    def timeout(self):
        return max(1.0, min(REQUEST_SECONDS, self.deadline - self.now()))

    def _graphql(self, headers, query, variables):
        response = self.client.Http().request(
            "POST", self.client.HASURA_URL, json_body={"query": query, "variables": variables},
            headers=headers, timeout=self.timeout(),
        )  # fmt: skip
        if response.status != 200:
            raise CaptureError(f"Hasura answered HTTP {response.status}")
        body = response.json()
        if body.get("errors"):
            raise CaptureError("Hasura answered: " + "; ".join(str(e.get("message", e)) for e in body["errors"]))
        return body["data"]

    def admin(self, query, variables):
        return self._graphql({"x-hasura-admin-secret": self.client.ENV["HASURA_ADMIN_SECRET"]}, query, variables)

    def as_admin_user(self, role, query, variables):
        if self.token is None:
            env = self.client.ENV
            response = self.client.Http().post(
                f"{self.client.KEYCLOAK_URL}/realms/{self.client.TENANT_REALM}/protocol/openid-connect/token",
                form={
                    "grant_type": "password", "client_id": "api-key-client",
                    "client_secret": env["API_KEY_CLIENT_SECRET"], "username": env["ADMIN_USERNAME"],
                    "password": env["ADMIN_PASSWORD"], "scope": "openid",
                },
                timeout=self.timeout(),
            )  # fmt: skip
            if response.status != 200:
                raise CaptureError(f"the administrator's token grant answered HTTP {response.status}")
            self.token = response.json()["access_token"]
        return self._graphql({"Authorization": f"Bearer {self.token}", "x-hasura-role": role}, query, variables)

    def download(self, url):
        response = self.client.Http().get(url, timeout=self.timeout())
        if response.status != 200:
            raise CaptureError(f"the download answered HTTP {response.status}")
        return response.body


class Schema:
    """The scalar columns of each table (and of the electoral log row), from Hasura's schema."""

    def __init__(self, services):
        self.services = services
        self.fields = None

    def columns(self, type_name):
        if self.fields is None:
            aliases = "\n".join(
                f't{index}: __type(name: "{name}") {{ name fields {{ name type {{ kind '
                f"ofType {{ kind ofType {{ kind ofType {{ kind }} }} }} }} }} }}"
                for index, name in enumerate(TYPES)
            )
            data = self.services.admin(f"query {{\n{aliases}\n}}", {})
            self.fields = {}
            for found in data.values():
                if found:
                    self.fields[found["name"]] = [f["name"] for f in found["fields"] or [] if _scalar(f["type"])]
        if not self.fields.get(type_name):
            raise CaptureError(f"Hasura's schema has no {type_name}")
        return self.fields[type_name]

    def rows(self, table, column, value, order="{id: asc}", limit=None):
        """Every scalar column of the rows of `table` whose uuid `column` is `value`."""
        extra = f", limit: {int(limit)}" if limit else ""
        query = (
            f"query ($value: uuid!) {{ rows: {table}(where: {{{column}: {{_eq: $value}}}}, "
            f"order_by: {order}{extra}) {{ {' '.join(self.columns(table))} }} }}"
        )
        return self.services.admin(query, {"value": value})["rows"]


def _scalar(kind):
    while kind.get("ofType"):
        kind = kind["ofType"]
    return kind.get("kind") in ("SCALAR", "ENUM")


def fetch_document(services, event, document):
    data = services.as_admin_user(DOCUMENT_ROLE, FETCH_DOCUMENT, {"event": event, "document": document})
    return services.download(data["fetchDocument"]["url"])


def admin_event(schema, event):
    rows = schema.rows("sequent_backend_election_event", "id", event)
    if len(rows) != 1:
        raise CaptureError(f"the event {event} is not stored")
    view = {"version": VERSION, "tenantId": rows[0].get("tenant_id"), "electionEvent": rows[0]}
    for key, table in EVENT_TABLES:
        view[key] = schema.rows(table, "election_event_id", event)
    return view


def preview_area(styles):
    """The area with the most published ballot styles; the lowest id among equals."""
    counts = {}
    for style in styles:
        counts[style["area_id"]] = counts.get(style["area_id"], 0) + 1
    return min(counts, key=lambda area: (-counts[area], str(area)))


def languages_of(event_row):
    configuration = ((event_row.get("presentation") or {}).get("language_conf") or {})
    default = configuration.get("default_language_code")
    languages = [code for code in configuration.get("enabled_language_codes") or [] if isinstance(code, str)]
    if not languages:
        languages = [default] if isinstance(default, str) and default else ["en"]
    return (default if default in languages else languages[0]), languages


def voter_preview(services, schema, event):
    """The voter-preview embed's `show` message for one area of the newest publication, or None
    when the event published no ballot."""
    publications = services.admin(PUBLICATION, {"event": event})["rows"]
    if not publications:
        return None
    publication = publications[0]
    styles = [
        row for row in services.admin(STYLES, {"event": event, "publication": publication["id"]})["rows"]
        if row.get("ballot_eml") and row.get("area_id")
    ]
    if not styles:
        raise CaptureError("the published ballot has no ballot style")
    area = preview_area(styles)
    ballot_styles = sorted(
        (json.loads(row["ballot_eml"]) for row in styles if row["area_id"] == area),
        key=lambda style: str(style.get("election_id")),
    )
    (event_row,) = schema.rows("sequent_backend_election_event", "id", event)
    published = publication.get("election_ids")
    elections = []
    # The publication preview opens every published election (prepare_publication_preview.rs).
    for election in schema.rows("sequent_backend_election", "election_event_id", event):
        if isinstance(published, list) and election["id"] not in published:
            continue
        election["status"] = dict(election.get("status") or {}, voting_status="OPEN")
        elections.append(election)
    language, languages = languages_of(event_row)
    return {
        "protocol": "sequent.voter-preview",
        "version": 2,
        "type": "show",
        "tenantId": event_row.get("tenant_id"),
        "areaId": area,
        "electionId": ballot_styles[0].get("election_id"),
        "screen": "start",
        "language": language,
        "languages": languages,
        "channel": "online",
        "document": {
            "ballot_styles": ballot_styles,
            "elections": elections,
            "election_event": event_row,
            "support_materials": [],
            "documents": [],
        },
    }


def event_logs(schema, event):
    tasks = schema.rows("sequent_backend_tasks_execution", "election_event_id", event, order="{created_at: asc}")
    return {"version": VERSION, "electionEventId": event, "tasks": tasks}


def electoral_log(capture, services, schema, event):
    fields = " ".join(schema.columns(LOG_ROW))
    query = (
        "query ($event: String, $limit: Int, $offset: Int) {\n"
        "  listElectoralLog(election_event_id: $event, limit: $limit, offset: $offset, order_by: {id: asc}) {\n"
        f"    items {{ {fields} }} total {{ aggregate {{ count }} }}\n"
        "  }\n}"
    )
    items, total, complete = [], None, False
    while len(items) < LOG_LIMIT and capture.remaining() > 0:
        page = services.as_admin_user(LOG_ROLE, query, {"event": event, "limit": LOG_PAGE, "offset": len(items)})
        listed = page["listElectoralLog"] or {}
        rows = listed.get("items") or []
        total = ((listed.get("total") or {}).get("aggregate") or {}).get("count", total)
        items.extend(rows)
        if len(rows) < LOG_PAGE or (total is not None and len(items) >= total):
            complete = True
            break
    if not complete:
        capture.problems.append(f"electoral log: kept the first {len(items)} of {total} entries")
    return {"version": VERSION, "electionEventId": event, "total": total, "items": items}


def admin_tally(schema, event):
    """The newest tally of the event as the admin portal's tally page reads it, or None."""
    sessions = schema.rows(
        "sequent_backend_tally_session", "election_event_id", event, order="{created_at: desc}", limit=1
    )
    if not sessions:
        return None
    session = sessions[0]
    executions = schema.rows(
        "sequent_backend_tally_session_execution", "tally_session_id", session["id"], order="{created_at: asc}"
    )
    results = {key: [] for key, _ in RESULT_TABLES}
    latest = latest_execution(executions)
    if latest is not None:
        for key, table in RESULT_TABLES:
            results[key] = schema.rows(table, "results_event_id", latest["results_event_id"])
    return {
        "version": VERSION,
        "tenantId": session.get("tenant_id"),
        "electionEventId": event,
        "tallySession": session,
        "executions": executions,
        "results": results,
    }


def latest_execution(executions):
    """The execution with results and the highest message id; the first among equals."""
    with_results = [row for row in executions if row.get("results_event_id")]
    return max(with_results, key=lambda row: row.get("current_message_id") or 0) if with_results else None


def tally_documents(capture, services, event, tally):
    latest = latest_execution(tally["executions"])
    if latest is None:
        capture.problems.append("tally documents: the tally has no execution with results")
        return
    documents = {"execution": latest.get("documents") or {}, "results": {}}
    rows = services.admin(RESULTS_EVENT, {"id": latest["results_event_id"]})["rows"]
    if rows:
        documents["results"] = rows[0].get("documents") or {}
    def download(name, kind, label, media_type, document):
        data = fetch_document(services, event, document)
        name, media_type = archive_type(name, media_type, data)
        capture.add_file(name, kind, label, media_type, data)

    for owner, key, name, kind, label, media_type in TALLY_DOCUMENTS:
        document = documents[owner].get(key)
        if isinstance(document, str) and document:
            capture.step(label.lower(), lambda: download(name, kind, label, media_type, document))


def last_log_line(logs):
    """The first line of the task's last log entry after ": ", or an empty string."""
    entries = [entry for entry in logs or [] if isinstance(entry, dict) and isinstance(entry.get("log_text"), str)
               and entry["log_text"]]
    lines = entries[-1]["log_text"].strip().splitlines() if entries else []
    return f": {lines[0]}" if lines else ""


def archive_type(name, media_type, data):
    """The file name and media type of a downloaded tally document.

    Velvet stores the tally archive under the key "tar_gz" as a plain tar, so the name
    follows the bytes: gzip data keeps ".tar.gz", anything else becomes ".tar".
    """
    if name.endswith(".tar.gz") and not data.startswith(GZIP):
        return name[: -len(".gz")], "application/x-tar"
    return name, media_type


def without_secret_members(data):
    """The export zip without the protocol manager signing keys, and the names left out.

    Windmill adds export_protocol_manager_keys-<event>.csv, the boards' private signing
    keys, to every export that includes publications (services/export/
    export_election_event.rs, both products); evidence never carries them.
    """
    source = zipfile.ZipFile(io.BytesIO(data))
    left_out = [info.filename for info in source.infolist() if SECRET_MEMBER.search(info.filename)]
    if not left_out:
        return data, []
    output = io.BytesIO()
    with zipfile.ZipFile(output, "w") as target:
        for info in source.infolist():
            if info.filename not in left_out:
                target.writestr(info, source.read(info))
    return output.getvalue(), left_out


def event_export(capture, services, event):
    started = services.as_admin_user(EXPORT_ROLE, EXPORT, {"event": event, "options": EXPORT_OPTIONS})
    export = started["export_election_event"] or {}
    document, task = export.get("document_id"), (export.get("task_execution") or {}).get("id")
    if not document or not task:
        raise CaptureError("harvest started no export task")
    while True:
        rows = services.admin(TASK_STATUS, {"id": task})["rows"]
        status = rows[0]["execution_status"] if rows else None
        if status == "SUCCESS":
            break
        if status in ("FAILED", "CANCELLED"):
            raise CaptureError(f"the export task ended {status}{last_log_line(rows[0].get('logs'))}")
        if capture.remaining() < EXPORT_POLL_SECONDS + 1:
            raise CaptureError(f"the export task was still {status} when the capture's time ran out")
        services.sleep(EXPORT_POLL_SECONDS)
    data = fetch_document(services, event, document)
    if not data.startswith(b"PK"):
        raise CaptureError("the exported document is not a zip archive")
    try:
        data, left_out = without_secret_members(data)
    except zipfile.BadZipFile as error:
        raise CaptureError(f"the exported document is not a readable zip archive: {error}") from None
    label = "Election event export"
    if left_out:
        label += " without the protocol manager keys"
    capture.add_file("election-event-export.zip", "event-export", label, "application/zip", data)


def collect(capture, services, event):
    """Every source in turn, cheapest first; each failure is a problem and the next one runs."""
    services = Budgeted(capture, services)
    schema = Schema(services)
    view = capture.step("admin event view", lambda: admin_event(schema, event))
    if view is not None:
        capture.step("admin event view", lambda: capture.add_view(
            "admin-event", "Event in the admin portal", "admin-event.json", view))
    preview = capture.step("voter preview", lambda: voter_preview(services, schema, event))
    if preview is not None:
        capture.step("voter preview", lambda: capture.add_view(
            "voter-ballot", "Ballot in the voting portal", "voter-preview.json", preview))
    logs = capture.step("event logs", lambda: event_logs(schema, event))
    if logs is not None:
        capture.step("event logs", lambda: capture.add_file(
            "event-logs.json", "event-log", "Event logs (tasks)", "application/json", dumps(logs)))
    log = capture.step("electoral log", lambda: electoral_log(capture, services, schema, event))
    if log is not None:
        capture.step("electoral log", lambda: capture.add_file(
            "electoral-log.json", "electoral-log", "Electoral log", "application/json", dumps(log)))
    tally = capture.step("tally view", lambda: admin_tally(schema, event))
    if tally is not None:
        capture.step("tally view", lambda: capture.add_view(
            "admin-tally", "Tally in the admin portal", "admin-tally.json", tally))
        capture.step("tally documents", lambda: tally_documents(capture, services, event, tally))
    # Last: it adds a task to the event and waits for it.
    capture.step("event export", lambda: event_export(capture, services, event))


def capture_case(test_id, name, status, source, event, services=None, environ=None):
    """Capture a finished case's evidence when the policy asks for it; the manifest, or None.

    `status` is Robot's final status of the case (PASS, FAIL, SKIP, NOT RUN), `source` its
    suite file and `event` the election event id the calling library holds. Never raises.
    """
    try:
        root = evidence_root(environ)
        if root is None or not event:
            return None
        reason = claim(root, test_id, source, status)
        if reason is None:
            return None
        product_name = None
        try:
            product_name = product()
        except ValueError:
            pass
        capture = None
        try:
            services = services if services is not None else StackServices()
            capture = Capture(root / test_id, services)
            collect(capture, services, event)
        except Exception as error:  # noqa: BLE001 - a capture error never fails the case
            if capture is None:
                capture = Capture(root / test_id, _Stopped())
            capture.problem("capture", error)
        return capture.finish(test_id, name, reason, event, product_name)
    except Exception:  # noqa: BLE001 - nor does a full disk or an unwritable root
        return None


class _Stopped:
    """The clock of a capture whose services could not start."""

    def now(self):
        return time.monotonic()


def capture_test(data, result, event):
    """capture_case for a Robot listener's end_test(data, result)."""
    try:
        test_id, name, status, source = result.id, result.name, result.status, data.source
    except AttributeError:
        return None
    return capture_case(test_id, name, status, source, event)
