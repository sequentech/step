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
# The VVPAT default template (sequentech/meta#15669): the velvet ballot-images
# pipe's second template, wrapped in the ballot images' system template.
VVPAT_COMMIT = "a0dee4a899c83525cc9befc7d02dcc6f9bb9f9d1"
ASSETS = ".devcontainer/minio/public-assets"
HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent


def show(path, commit=SOURCE_COMMIT):
    return subprocess.run(
        ["git", "-C", str(ROOT), "show", f"{commit}:{path}"],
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

# VVPAT slips: velvet's ballot-images TemplateData, one record per ballot.
# Synthetic: no voter, tracker or receipt data exists in this shape.
def candidate(cid, name):
    return {"id": cid, "name": name}


def contest(cid, name, max_votes, candidates):
    return {"id": cid, "name": name, "max_votes": max_votes, "min_votes": 0,
            "candidates": [candidate(*c) for c in candidates]}


PRESIDENT = contest("c-pres", "PRESIDENT", 1,
                    [("p-1", "1. SAMPLE, ALEX"), ("p-2", "2. TESTING, BLAIR")])
SENATOR = contest("c-sen", "SENATOR", 2,
                  [("s-1", "1. FIXTURE, CASEY"), ("s-2", "2. DEMO, DANA"),
                   ("s-3", "3. MOCK, EMERY")])


def choices(c, selected_ids, signature):
    return {
        "contest": c,
        "decoded_choices": [
            {"choice": {"id": cand["id"], "selected": 0 if cand["id"] in selected_ids else -1,
                        "write_in_text": ""},
             "candidate": cand}
            for cand in c["candidates"]
        ],
        "undervotes": c["max_votes"] - len(selected_ids), "overvotes": 0,
        "is_undervote": len(selected_ids) < c["max_votes"], "is_overvote": False,
        "digital_signature": signature, "sign_data": f"{c['id']}|{'+'.join(selected_ids) or '-'}",
        "page_number": 1,
    }


def ballot(serial, marks, blank=False, invalid=False):
    return {
        "id": serial, "encoded_vote": "SYNTHETIC-" + serial, "is_invalid": invalid, "is_blank": blank,
        "contest_choices": [choices(c, ids, ("9c" * 32)[: 16 + n])
                            for n, (c, ids) in enumerate(marks)],
    }


def vvpat_ballots(prefix):
    return [
        ballot(f"{prefix}-0001", [(PRESIDENT, ["p-1"]), (SENATOR, ["s-1", "s-3"])]),
        # NO VOTE in one contest.
        ballot(f"{prefix}-0002", [(PRESIDENT, []), (SENATOR, ["s-2"])]),
        ballot(f"{prefix}-0003", [(PRESIDENT, []), (SENATOR, [])], blank=True),
        ballot(f"{prefix}-0004", [(PRESIDENT, ["p-1", "p-2"]), (SENATOR, [])], invalid=True),
    ]


def vvpat(election_name, area_name, country, prefix, precinct, post):
    return {
        "extra_data": {"title": "VVPAT", "file_qrcode_lib": "/assets/qrcode.min.js"},
        "report_options": {"country": country},
        "data": {
            "election_name": election_name, "election_alias": election_name,
            "area": area_name,
            "election_annotations": {
                "clustered_precint_id": precinct + "A", "pollcenter_code": "PP-" + precinct,
                "geographical_region": "Example Region", "post": post,
            },
            "execution_annotations": {
                **{k: v for k, v in ANNOTATIONS.items() if v is not None},
                "app_version": "0.0.0-synthetic",
                "software_version": "0.0.0-synthetic",
                "app_hash": "be" * 20,
                "configuration_revision": "7",
                "report_hash": "ad" * 32,
                "configuration_manifest_sha256": "6f" * 32,
            },
            "ballot_data": vvpat_ballots(prefix),
        },
    }


VVPAT_CHOICE = O({"choice": O({"id": S, "selected": N, "write_in_text": S}),
                  "candidate": O({"id": S, "name": S})})
VVPAT_SCHEMA = schema({
    "extra_data": O({"title": S, "file_qrcode_lib": S}),
    "report_options": O({"country": {"type": ["string", "null"]}}),
    "data": O({
        "election_name": S, "election_alias": S, "area": S,
        "election_annotations": O({"clustered_precint_id": S, "pollcenter_code": S,
                                   "geographical_region": S, "post": S}),
        "execution_annotations": O({"date_printed": S, "software_version": S, "app_version": S,
                                    "app_hash": S, "configuration_revision": S,
                                    "report_hash": S, "configuration_manifest_sha256": S}),
        "ballot_data": A(O({
            "id": S, "encoded_vote": S, "is_invalid": B, "is_blank": B,
            "contest_choices": A(O({
                "contest": O({"name": S, "max_votes": N}),
                "decoded_choices": A(VVPAT_CHOICE),
                "undervotes": N, "overvotes": N, "is_undervote": B, "is_overvote": B,
                "digital_signature": S, "sign_data": S,
            })),
        })),
    }),
})

# The slip variables the template may use (for Studio slip templates).
VVPAT_VARIABLES = [
    "extra_data.title", "extra_data.file_qrcode_lib", "report_options.country",
    "data.election_name", "data.area",
    "data.election_annotations.clustered_precint_id", "data.election_annotations.pollcenter_code",
    "data.election_annotations.geographical_region", "data.election_annotations.post",
    "data.execution_annotations.date_printed", "data.execution_annotations.software_version",
    "data.execution_annotations.app_version", "data.execution_annotations.app_hash",
    "data.execution_annotations.configuration_revision",
    "data.execution_annotations.report_hash",
    "data.execution_annotations.configuration_manifest_sha256",
    "data.ballot_data[].id", "data.ballot_data[].encoded_vote",
    "data.ballot_data[].is_invalid", "data.ballot_data[].is_blank",
    "data.ballot_data[].contest_choices[].contest.name",
    "data.ballot_data[].contest_choices[].contest.max_votes",
    "data.ballot_data[].contest_choices[].undervotes",
    "data.ballot_data[].contest_choices[].overvotes",
    "data.ballot_data[].contest_choices[].decoded_choices[].choice.selected",
    "data.ballot_data[].contest_choices[].decoded_choices[].candidate.name",
    "data.ballot_data[].contest_choices[].is_undervote",
    "data.ballot_data[].contest_choices[].is_overvote",
    "data.ballot_data[].contest_choices[].digital_signature",
    "data.ballot_data[].contest_choices[].sign_data",
]

VVPAT_PATHS = {
    "user": "packages/velvet/src/resources/vvpat_user.hbs",
    "system": f"{ASSETS}/ballot_images_system.hbs",
    "extraConfig": f"{ASSETS}/ballot_images_extra_config.json",
}
# Condensed A4, six slips a page: velvet's default_vvpat_pdf_options.
VVPAT_PDF = {"paper_width": 8.27, "paper_height": 11.69, "margin_top": 0.6,
             "margin_bottom": 0.6, "margin_left": 0.5, "margin_right": 0.5,
             "display_header_footer": True, "print_background": True, "scale": 1,
             "landscape": False, "prefer_css_page_size": False}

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
    ("vvpat", "VVPAT slips (OVCS)",
     "Voter Verified Paper Audit Trail: the second type of ballot images, one slip per ballot "
     "in ballot order with each contest's voted choices, NO VOTE or ABSTENTION, a QR and the "
     "ballot images' digital signature as security markings, and no tracker or voter linkage. "
     "Per Post, All Posts (no election) or per country (report_options.country). "
     "RFP: Annex A D.5 5.2; TOR 6.6.2.",
     VVPAT_SCHEMA,
     [("One Post", vvpat("Example Post A", "Region North", None, "PA-RN", "APTH0001", "Example Post A")),
      ("All Posts", vvpat("All Posts", "All areas", None, "ALL", "-", "All Posts")),
      ("Per country", vvpat("Example Post B", "Region East", "Example Country", "PB-RE",
                            "APTH0002", "Example Post B"))]),
]


def main():
    v1 = json.loads((HERE / "v1" / "catalog.json").read_text())
    shared = next(r for r in v1["reports"] if r["id"] == "manual_verification")
    reports = []
    for report_id, label, description, data_schema, scenarios in FAMILIES:
        commit = VVPAT_COMMIT if report_id == "vvpat" else SOURCE_COMMIT
        paths = VVPAT_PATHS if report_id == "vvpat" else {
            "user": f"{ASSETS}/{report_id}_user.hbs",
            "system": f"{ASSETS}/{report_id}_system.hbs",
            "data": f"{ASSETS}/{report_id}.json",
            "extraConfig": f"{ASSETS}/{report_id}_extra_config.json",
        }
        source, wrapper = show(paths["user"], commit), show(paths["system"], commit)
        source_sha = sha(source)
        # VVPAT has no step sample file: its scenarios are the samples.
        sample = show(paths["data"], commit) if "data" in paths else json.dumps(scenarios[0][1])
        extra = json.loads(show(paths["extraConfig"], commit))
        if report_id == "vvpat":
            extra["pdf_options"] = {**extra["pdf_options"], **VVPAT_PDF}
            for channel in ("email_config",):
                extra["communication_templates"][channel]["subject"] = "Sequent Online Voting - VVPAT"
        reports.append({
            "id": report_id, "label": label, "description": description,
            "baseName": report_id, "release": "ovcs", "sourceCommit": commit,
            "exportTarget": "database", "templateType": report_id.upper(),
            "sourcePaths": paths,
            "sourceSha256": source_sha, "wrapperSha256": sha(wrapper), "sampleSha256": sha(sample),
            "sourceExact": True, "wrapperExact": True, "sampleExact": False,
            "compatibilityNotes": ["Synthetic Studio scenarios replace the step sample data."]
            + (["Variables: " + ", ".join(VVPAT_VARIABLES)] if report_id == "vvpat" else []),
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
