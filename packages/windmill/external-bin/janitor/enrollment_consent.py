# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only

"""
One consent checkbox at COMELEC voter enrollment (sequentech/meta#15531).

The COMELEC event realm used to show two required checkboxes: the channel
opt-in (`messaging.consent`, which voter-enrollment checks before it sends a
code and records with the realm's consent wording version) and the privacy
acceptance (the `termsOfService` user-profile attribute). The realm in
templates/COMELEC/keycloak.hbs now asks only the first, with the privacy
disclosure in its wording, and records the new wording version.

A workbook that carries its own whole realm in the Parameters sheet's
`keycloak_event_realm` row does not change with the template. Rather than
editing that row (a realm split over many cells), add the rows this prints:

    python3 enrollment_consent.py workbook.xlsx

Each line is a Parameters row, tab separated: type, key, value. The realm
patches merge into the carried realm when the package is built.
"""

import copy
import html
import json
import re
import sys
import zipfile
from pathlib import Path

TEMPLATE = Path(__file__).resolve().parent / "templates/COMELEC/keycloak.hbs"

PROFILE_PROVIDER = "org.keycloak.userprofile.UserProfileProvider"
PROFILE_CONFIG = "kc.user.profile.config"
PRIVACY_ATTRIBUTE = "termsOfService"
CONSENT_VERSION = "sequent.message-consent-version"
CONSENT_TEXTS = ("messaging.consent", "messaging.consent.required")


def load_template():
    # The template's handlebars expressions are all inside JSON strings.
    return json.loads(TEMPLATE.read_text(encoding="utf-8"))


def user_profile(realm):
    component = realm["components"][PROFILE_PROVIDER][0]
    return component, json.loads(component["config"][PROFILE_CONFIG][0])


def privacy_off_the_form(profile):
    """Keep the attribute for the voters who accepted it, but off the form."""
    profile = copy.deepcopy(profile)
    for attribute in profile["attributes"]:
        if attribute["name"] == PRIVACY_ATTRIBUTE:
            attribute.pop("required", None)
            attribute["permissions"] = {"view": ["admin"], "edit": ["admin"]}
            return profile
    raise ValueError(f"the realm's user profile has no '{PRIVACY_ATTRIBUTE}' attribute")


def single_consent_rows(realm, template):
    """The Parameters rows that give `realm` the template's single consent."""
    component, profile = user_profile(realm)
    component = copy.deepcopy(component)
    component["config"][PROFILE_CONFIG] = [
        json.dumps(privacy_off_the_form(profile), separators=(",", ":"), ensure_ascii=False)
    ]
    texts = {
        locale: {key: template["localizationTexts"][locale][key] for key in CONSENT_TEXTS}
        for locale in ("en", "tl")
    }
    version = {CONSENT_VERSION: template["attributes"][CONSENT_VERSION]}

    def compact(value):
        return json.dumps(value, separators=(",", ":"), ensure_ascii=False)

    return [
        ("keycloak_event_realm.components", compact({PROFILE_PROVIDER: [component]})),
        ("keycloak_event_realm.localizationTexts", compact(texts)),
        ("keycloak_event_realm.attributes", compact(version)),
    ]


def workbook_realm(path):
    """The whole realm a workbook's Parameters sheet carries, over its continuation cells."""
    book = zipfile.ZipFile(path)
    strings = [
        html.unescape("".join(re.findall(r"<t[^>]*>(.*?)</t>", item, re.S)))
        for item in re.findall(r"<si>(.*?)</si>", book.read("xl/sharedStrings.xml").decode(), re.S)
    ]
    workbook = book.read("xl/workbook.xml").decode()
    rels = book.read("xl/_rels/workbook.xml.rels").decode()
    sheet = re.search(r'<sheet [^>]*name="Parameters"[^>]*r:id="([^"]+)"', workbook)
    if sheet is None:
        raise ValueError("the workbook has no Parameters sheet")
    target = re.search(rf'Id="{sheet.group(1)}"[^>]*Target="([^"]+)"', rels) or re.search(
        rf'Target="([^"]+)"[^>]*Id="{sheet.group(1)}"', rels
    )
    xml = book.read("xl/" + target.group(1).lstrip("/").removeprefix("xl/")).decode()
    for row in re.findall(r"<row[^>]*>(.*?)</row>", xml, re.S):
        cells = {}
        for attributes, body in re.findall(r"<c ([^>]*?)(?:/>|>(.*?)</c>)", row, re.S):
            column = re.search(r'r="([A-Z]+)\d+"', attributes).group(1)
            value = re.search(r"<v>(.*?)</v>", body or "")
            text = (
                html.unescape(value.group(1))
                if value
                else html.unescape("".join(re.findall(r"<t[^>]*>(.*?)</t>", body or "", re.S)))
            )
            cells[column] = strings[int(text)] if 't="s"' in attributes and text else text
        # Columns: A type, B key, C value, and the value's continuation cells after it.
        if cells.get("B", "").strip() == "keycloak_event_realm":
            ordered = sorted(cells, key=lambda column: (len(column), column))
            return json.loads("".join(cells[column] for column in ordered if column not in ("A", "B")))
    raise ValueError("the Parameters sheet has no keycloak_event_realm row")


def main(argv):
    if len(argv) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    for key, value in single_consent_rows(workbook_realm(argv[1]), load_template()):
        print(f"event\t{key}\t{value}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
