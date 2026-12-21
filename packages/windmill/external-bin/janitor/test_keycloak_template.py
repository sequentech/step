# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only

"""
The COMELEC event realm reads the passport middle name with viz-ocr
(sequentech/meta#15823). Run with `python3 -m unittest test_keycloak_template`
from this directory.
"""

import json
import unittest
from pathlib import Path

from pybars import Compiler

TEMPLATE = Path(__file__).resolve().parent / "templates/COMELEC/keycloak.hbs"

VIZ_MIDDLE_NAME_RULE = {
    "UserAttribute": "middleName",
    "process": "viz",
    "attributePath": "/middle_name",
    "type": "text",
}


def rendered_realm():
    """The template rendered with the context run.py's gen_keycloak_context builds."""
    context = {
        "embassy_list": '\\"Embassy\\"',
        "country_list": '\\"Country/Embassy\\"',
        "scanovate_liveness_url": "",
        "scanovate_liveness_secret": "",
        "scanovate_face_match_url": "",
        "scanovate_document_liveness_url": "",
    }
    for document in ("philis_id", "seaman_book", "passport", "driver_license", "ibp"):
        context[f"{document}_scanovate_min_biometric_score"] = 0.67
    template = Compiler().compile(TEMPLATE.read_text(encoding="utf-8"))
    return json.loads(template(context))


def authenticator_config(realm, alias):
    for config in realm["authenticatorConfig"]:
        if config["alias"] == alias:
            return config["config"]
    raise AssertionError(f"no authenticator config '{alias}'")


class KeycloakTemplateTest(unittest.TestCase):
    def test_passport_store_rules_read_the_middle_name_with_viz_ocr(self):
        config = authenticator_config(rendered_realm(), "scanovate-registration")
        store = json.loads(config["attributes-to-store"])

        self.assertIn(VIZ_MIDDLE_NAME_RULE, store["philippinePassport"])


if __name__ == "__main__":
    unittest.main()
