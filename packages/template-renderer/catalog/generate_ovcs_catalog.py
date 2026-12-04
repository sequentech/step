#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Generate catalog/ovcs/catalog.json, the OVCS section of the Studio catalog.

The two OVCS report types (ENROLLMENT_STATUS and CONFIGURATION_REPORT) were
added after release/10.0 by step #4747, so they live beside the pinned 10.0
catalog instead of inside it. Sources come from SOURCE_COMMIT; the scenarios
below are synthetic (fake names and hashes, no voter data).

    python3 catalog/generate_ovcs_catalog.py   # from packages/template-renderer
"""
import hashlib
import json
import pathlib
import subprocess

SOURCE_COMMIT = "5fe8a90822f940985052679d1351fe34edddf689"
ASSETS = ".devcontainer/minio/public-assets"
HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent


def show(path):
    return subprocess.run(
        ["git", "-C", str(ROOT), "show", f"{SOURCE_COMMIT}:{path}"],
        check=True, capture_output=True, text=True,
    ).stdout


def sha(text):
    return hashlib.sha256(text.encode()).hexdigest()


ANNOTATIONS = {
    "date_printed": "2028-05-02T09:00:00Z",
    "report_hash": "-",
    "app_version": "-",
    "software_version": "-",
    "app_hash": "-",
    "executer_username": None,
    "results_hash": None,
}


def row(number, applicant, status, portal, mode, reason, decided_by):
    return {
        "number": number, "application_id": f"app-{number:04d}",
        "applicant": applicant, "status": status, "portal": portal,
        "approval_mode": mode, "reason": reason, "decided_by": decided_by,
    }


def area(election, external, post, area_id, name, rows):
    count = lambda s: sum(r["status"] == s for r in rows)
    return {
        "election_id": election, "election_external_id": external, "post": post,
        "area_id": area_id, "area": name,
        "approved": count("APPROVED"),
        "manual_verification": count("MANUAL VERIFICATION"),
        "disapproved": count("DISAPPROVED"),
        "rows": rows,
    }


def enrollment(all_posts, areas):
    rows = [r for a in areas for r in a["rows"]]
    return {
        "all_posts": all_posts, "total": len(rows),
        "approved": sum(a["approved"] for a in areas),
        "manual_verification": sum(a["manual_verification"] for a in areas),
        "disapproved": sum(a["disapproved"] for a in areas),
        "areas": areas, "execution_annotations": ANNOTATIONS,
    }


POST_A = [
    area("post-a", "PA", "Example Post A", "area-a1", "Region North", [
        row(1, "Sample, Alex", "APPROVED", "SBEI", "SBEI", "-", "sbei-a-1"),
        row(2, "Testing, Blair", "APPROVED", "-", "System", "-", "-"),
        row(3, "Fixture, Casey", "DISAPPROVED", "Admin", "OFOV",
            "no-matching-voter: no record with this name and birth date", "ofov-1"),
    ]),
    area("post-a", "PA", "Example Post A", "area-a2", "Region South", [
        row(1, "Demo, Dana", "MANUAL VERIFICATION", "-", "-",
            "details-differ: birth place differs from the voter list", "-"),
        row(2, "Mock, Emery", "APPROVED", "SBEI", "SBEI", "-", "sbei-a-2"),
    ]),
]
POST_B = [
    area("post-b", "PB", "Example Post B", "area-b1", "Region East", [
        row(1, "Placeholder, Finley", "DISAPPROVED", "SBEI", "SBEI",
            "duplicate-application: an earlier application is approved", "sbei-b-1"),
        row(2, "Dummy, Gray", "MANUAL VERIFICATION", "-", "-",
            "photo-unclear: ID photo is not legible", "-"),
    ]),
    area("post-b", "PB", "Example Post B", "area-b2", "Region West", []),
]

CONFIG_ROWS = [
    {"section": "Ballot design", "item": "PA / Region North", "detail": "version 2, sha256 " + "1a" * 32},
    {"section": "Ballot design", "item": "PB / Region East", "detail": "version 1, sha256 " + "2b" * 32},
    {"section": "Report", "item": "ENROLLMENT_STATUS", "detail": "formats pdf csv, copies 1, template enrollment-status, template sha256 " + "3c" * 32},
    {"section": "Companion event", "item": "Example Post B event", "detail": "external id example-pb"},
    {"section": "Approval", "item": "Configuration revision 7", "detail": "approved by example-approver-1"},
    {"section": "File", "item": "event.zip", "detail": "sha256 " + "4d" * 32 + " (10240 bytes)"},
    {"section": "File", "item": "event.zip/ballots.json", "detail": "sha256 " + "5e" * 32 + " (2048 bytes)"},
]


def configuration(revision, previous):
    data = {
        "configuration": "example-ovcs-config", "configuration_name": "Example OV configuration",
        "revision": revision, "manifest_sha256": "6f" * 32, "content_sha256": "7a" * 32,
        "previous_revision": None, "previous_manifest_sha256": None,
        "produced_at": "2028-05-01T12:00:00Z", "rows": CONFIG_ROWS,
        "execution_annotations": ANNOTATIONS,
    }
    if previous:
        data["previous_revision"] = revision - 1
        data["previous_manifest_sha256"] = "8b" * 32
    return data


def schema(properties):
    return {"type": "object", "properties": properties, "additionalProperties": True}


S, N, B, A, O = ({"type": "string"}, {"type": "number"}, {"type": "boolean"},
                 lambda item: {"type": "array", "items": item}, lambda p: schema(p))
ENROLLMENT_SCHEMA = schema({
    "all_posts": B, "total": N, "approved": N, "manual_verification": N, "disapproved": N,
    "areas": A(O({
        "election_id": S, "election_external_id": S, "post": S, "area_id": S, "area": S,
        "approved": N, "manual_verification": N, "disapproved": N,
        "rows": A(O({k: (N if k == "number" else S) for k in (
            "number", "application_id", "applicant", "status", "portal",
            "approval_mode", "reason", "decided_by")})),
    })),
    "execution_annotations": {"type": "object"},
})
CONFIGURATION_SCHEMA = schema({
    "configuration": S, "configuration_name": S, "revision": N,
    "manifest_sha256": S, "content_sha256": S,
    "previous_revision": {"type": ["number", "null"]},
    "previous_manifest_sha256": {"type": ["string", "null"]},
    "produced_at": S,
    "rows": A(O({"section": S, "item": S, "detail": S})),
    "execution_annotations": {"type": "object"},
})

FAMILIES = [
    ("enrollment_status", "Enrollment status list (OVCS)",
     "Enrollment Status List of overseas voter applications, for one Post or All Posts, "
     "per area: APPROVED, MANUAL VERIFICATION and DISAPPROVED with portal, mode of approval, "
     "reason and deciding officer. RFP: PQRI D.2; BB1 Validation Matrix.",
     ENROLLMENT_SCHEMA,
     [("One Post", enrollment(False, POST_A)), ("All Posts", enrollment(True, POST_A + POST_B))]),
    ("configuration_report", "EMS-OV configuration report (OVCS)",
     "EMS-OV Configuration Report: the imported configuration package's revision, manifest "
     "and content SHA-256, ballot designs, report settings, companion events, approvals and "
     "every package file with its SHA-256. RFP: Annex A D.1 3.3; TOR 2.5.2.1.",
     CONFIGURATION_SCHEMA,
     [("Revision 7", configuration(7, True)), ("First revision", configuration(1, False))]),
]


def main():
    v1 = json.loads((HERE / "v1" / "catalog.json").read_text())
    shared = next(r for r in v1["reports"] if r["id"] == "manual_verification")
    reports = []
    for report_id, label, description, data_schema, scenarios in FAMILIES:
        paths = {
            "user": f"{ASSETS}/{report_id}_user.hbs",
            "system": f"{ASSETS}/{report_id}_system.hbs",
            "data": f"{ASSETS}/{report_id}.json",
            "extraConfig": f"{ASSETS}/{report_id}_extra_config.json",
        }
        source, wrapper, sample = show(paths["user"]), show(paths["system"]), show(paths["data"])
        extra = json.loads(show(paths["extraConfig"]))
        reports.append({
            "id": report_id, "label": label, "description": description,
            "baseName": report_id, "release": "ovcs", "sourceCommit": SOURCE_COMMIT,
            "exportTarget": "database", "templateType": report_id.upper(),
            "sourcePaths": paths,
            "sourceSha256": sha(source), "wrapperSha256": sha(wrapper), "sampleSha256": sha(sample),
            "sourceExact": True, "wrapperExact": True, "sampleExact": False,
            "compatibilityNotes": ["Synthetic Studio scenarios replace the step sample data."],
            "source": source, "wrapper": wrapper,
            "systemData": shared["systemData"], "communicationData": shared["communicationData"],
            "previewAssets": shared["previewAssets"],
            "configuration": {
                **extra,
                "email": extra["communication_templates"]["email_config"],
                "sms": extra["communication_templates"]["sms_config"],
            },
            "schema": data_schema,
            "scenarios": [{"name": n, "data": d} for n, d in scenarios],
            "defaultLanguage": "en", "supportedLanguages": ["en"], "translations": {"en": {}},
        })
    catalog = {"version": 1, "id": "ovcs", "label": "OVCS", "release": "ovcs",
               "sourceCommit": SOURCE_COMMIT, "reports": reports}
    out = HERE / "ovcs" / "catalog.json"
    out.write_text(json.dumps(catalog, indent=1, ensure_ascii=False) + "\n")
    print(f"wrote {out}")


if __name__ == "__main__":
    main()
