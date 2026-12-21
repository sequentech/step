# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only

"""
One consent checkbox at COMELEC voter enrollment (sequentech/meta#15531).
Run with `python3 -m unittest test_enrollment_consent` from this directory.
"""

import copy
import json
import re
import unittest

import enrollment_consent as consent


def rendered_template():
    """The template with its option lists filled, as run.py renders them."""
    realm = consent.load_template()
    component = realm["components"][consent.PROFILE_PROVIDER][0]
    raw = component["config"][consent.PROFILE_CONFIG][0]
    component["config"][consent.PROFILE_CONFIG] = [
        re.sub(r"\{\{\{(\w+)\}\}\}", r'"\1"', raw)
    ]
    return realm


TEMPLATE = rendered_template()

EN_DISCLOSURE = (
    "By proceeding with accomplishing this form, you give consent to the processing of your "
    "personal information by the Commission on Elections, pursuant to its mandate in relation "
    "to the conduct elections."
)
TL_DISCLOSURE = (
    "Sa pagpapatuloy sa pagsagot sa form na ito, nagbibigay ka ng pahintulot sa Commission on "
    "Elections sa pagproseso ng iyong personal na impormasyon, alinsunod sa mandato nito "
    "kaugnay sa pagsasagawa ng mga halalan."
)


def privacy_attribute(realm):
    _, profile = consent.user_profile(realm)
    return next(a for a in profile["attributes"] if a["name"] == consent.PRIVACY_ATTRIBUTE)


def deep_merge(base, override):
    """sequent-core's paths::deep_merge: objects merge, anything else replaces."""
    if isinstance(base, dict) and isinstance(override, dict):
        merged = dict(base)
        for key, value in override.items():
            merged[key] = deep_merge(merged[key], value) if key in merged else value
        return merged
    return override


class TemplateTest(unittest.TestCase):
    def test_the_privacy_attribute_is_not_a_second_checkbox(self):
        attribute = privacy_attribute(TEMPLATE)
        # Not required, and not visible to the voter: not on the enrollment form.
        self.assertNotIn("required", attribute)
        self.assertEqual(attribute["permissions"], {"view": ["admin"], "edit": ["admin"]})

    def test_the_channel_consent_carries_the_privacy_disclosure_in_english_and_tagalog(self):
        texts = TEMPLATE["localizationTexts"]
        for locale, disclosure in (("en", EN_DISCLOSURE), ("tl", TL_DISCLOSURE)):
            self.assertEqual(texts[locale]["termsOfServiceText"], disclosure)
            label = texts[locale]["messaging.consent"]
            self.assertIn(disclosure, label, locale)
            # Organization and channel, as voter-enrollment formats it.
            self.assertIn("{0}", label, locale)
            self.assertIn("{1}", label, locale)
            self.assertIn("{0}", texts[locale]["messaging.consent.required"], locale)
            # Keycloak's MessageFormat drops single quotes.
            self.assertNotIn("'", label, locale)

    def test_the_new_wording_has_its_own_consent_version(self):
        # Recorded with each voter's consent; "1" is the wording without the disclosure.
        self.assertEqual(TEMPLATE["attributes"][consent.CONSENT_VERSION], "2")


class WorkbookRowsTest(unittest.TestCase):
    def old_realm(self):
        """A realm as workbooks carried it: the privacy box required, the old wording."""
        realm = copy.deepcopy(TEMPLATE)
        component, profile = consent.user_profile(realm)
        attribute = next(a for a in profile["attributes"] if a["name"] == "termsOfService")
        attribute["required"] = {"roles": ["user"]}
        attribute["permissions"] = {"view": ["admin", "user"], "edit": ["admin", "user"]}
        profile["attributes"].append({"name": "census-only", "permissions": {"view": ["admin"]}})
        component["config"][consent.PROFILE_CONFIG] = [json.dumps(profile)]
        del realm["attributes"][consent.CONSENT_VERSION]
        for locale in ("en", "tl"):
            for key in consent.CONSENT_TEXTS:
                del realm["localizationTexts"][locale][key]
        return realm

    def test_the_rows_give_a_carried_realm_the_single_consent(self):
        realm = self.old_realm()
        rows = consent.single_consent_rows(realm, TEMPLATE)
        patch = {}
        for key, value in rows:
            path = key.removeprefix("keycloak_event_realm.")
            self.assertNotIn(".", path, "a dotted path cannot hold a key with a dot")
            patch[path] = json.loads(value)
        built = deep_merge(realm, patch)

        self.assertEqual(privacy_attribute(built), privacy_attribute(TEMPLATE))
        _, profile = consent.user_profile(built)
        # The rest of the carried profile is kept as it was.
        self.assertIn("census-only", [a["name"] for a in profile["attributes"]])
        self.assertEqual(built["attributes"][consent.CONSENT_VERSION], "2")
        for locale in ("en", "tl"):
            for key in consent.CONSENT_TEXTS:
                self.assertEqual(
                    built["localizationTexts"][locale][key],
                    TEMPLATE["localizationTexts"][locale][key],
                )
            # Nothing else in the locale is replaced.
            self.assertEqual(
                built["localizationTexts"][locale]["termsOfServiceText"],
                realm["localizationTexts"][locale]["termsOfServiceText"],
            )
        # Other realm attributes stay.
        self.assertEqual(built["attributes"]["acr.loa.map"], realm["attributes"]["acr.loa.map"])

    def test_a_realm_without_the_privacy_attribute_is_refused(self):
        realm = self.old_realm()
        component, profile = consent.user_profile(realm)
        profile["attributes"] = [a for a in profile["attributes"] if a["name"] != "termsOfService"]
        component["config"][consent.PROFILE_CONFIG] = [json.dumps(profile)]
        with self.assertRaises(ValueError):
            consent.single_consent_rows(realm, TEMPLATE)


if __name__ == "__main__":
    unittest.main()
