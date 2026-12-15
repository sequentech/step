# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""TallyStack keywords whose check differs by product (common/product.py), on canned rows."""

import os
import unittest
from unittest import mock

from scripts.e2e.robot.battery.tally.TallyStack import TallyStack

OVCS = {"STEP_E2E_PRODUCT": "ovcs"}
RELEASE = {"STEP_E2E_PRODUCT": "release-10.1"}


class Admin:
    """Answers the tally session and key ceremony queries with fixed rows."""

    def __init__(self, configuration=None, ceremony_status=None, trustees=("t1", "t2")):
        self.configuration = configuration or {}
        self.ceremony_status = ceremony_status or {}
        self.trustees = trustees

    def query(self, query, variables=None):
        if "sequent_backend_tally_session(" in query:
            return {"rows": [{"configuration": self.configuration}]}
        if "sequent_backend_keys_ceremony(" in query:
            return {"rows": [{"trustee_ids": ["i1", "i2"], "execution_status": "SUCCESS",
                              "status": self.ceremony_status}]}  # fmt: skip
        if "sequent_backend_trustee(" in query:
            return {"rows": [{"name": name} for name in self.trustees]}
        raise AssertionError(f"Unexpected query {query}")


def stack(admin, styles=()):
    under_test = TallyStack.__new__(TallyStack)
    under_test.admin = admin
    under_test.session = "s1"
    under_test.ceremony = "k1"
    under_test.area_ids = {"North": "a-north"}
    under_test.published_styles = lambda: list(styles)
    return under_test


class RecordedConfiguration(unittest.TestCase):
    RECORDED = {"weighted_voting_policy": "disabled-weighted-voting", "batch_anonymity_policy": "warn"}

    @mock.patch.dict(os.environ, OVCS)
    def test_ovcs_compares_the_batch_anonymity_policy(self):
        stack(Admin(self.RECORDED)).recorded_configuration(batch_anonymity_policy="warn")
        with self.assertRaises(AssertionError):
            stack(Admin(self.RECORDED)).recorded_configuration(batch_anonymity_policy="refuse")

    @mock.patch.dict(os.environ, RELEASE)
    def test_release_requires_no_batch_anonymity_policy(self):
        recorded = {"weighted_voting_policy": "disabled-weighted-voting"}
        stack(Admin(recorded)).recorded_configuration(
            weighted_voting_policy="disabled-weighted-voting", batch_anonymity_policy="warn"
        )
        with self.assertRaises(AssertionError):
            stack(Admin(self.RECORDED)).recorded_configuration(batch_anonymity_policy="warn")

    @mock.patch.dict(os.environ, RELEASE)
    def test_release_still_compares_the_other_fields(self):
        with self.assertRaises(AssertionError):
            stack(Admin(self.RECORDED)).recorded_configuration(weighted_voting_policy="voters-weighted-voting")


class CeremonyKey(unittest.TestCase):
    TRUSTEES = [{"name": "t1", "status": "KEY_GENERATED"}, {"name": "t2", "status": "KEY_CHECKED"}]

    @mock.patch.dict(os.environ, OVCS)
    def test_ovcs_needs_the_joint_key_hash(self):
        stack(Admin(ceremony_status={"trustees": self.TRUSTEES, "public_key_hash": "h"})).trustees_derived()
        with self.assertRaises(AssertionError):
            stack(Admin(ceremony_status={"trustees": self.TRUSTEES, "public_key": "pk"})).trustees_derived()

    @mock.patch.dict(os.environ, RELEASE)
    def test_release_needs_the_joint_public_key(self):
        stack(Admin(ceremony_status={"trustees": self.TRUSTEES, "public_key": "pk"})).trustees_derived()
        waiting = [{"name": "t1", "status": "WAITING"}, self.TRUSTEES[1]]
        with self.assertRaises(AssertionError):
            stack(Admin(ceremony_status={"trustees": waiting, "public_key": "pk"})).trustees_derived()

    @mock.patch.dict(os.environ, OVCS)
    def test_ovcs_style_names_the_ceremony(self):
        style = {"area_id": "a-north", "public_key": {"public_key": "pk", "keys_ceremony_id": "k1"}}
        stack(Admin(), [style]).style_uses_ceremony("North")
        other = {"area_id": "a-north", "public_key": {"public_key": "pk", "keys_ceremony_id": "k2"}}
        with self.assertRaises(AssertionError):
            stack(Admin(), [other]).style_uses_ceremony("North")

    @mock.patch.dict(os.environ, RELEASE)
    def test_release_style_carries_the_ceremony_key(self):
        style = {"area_id": "a-north", "public_key": {"public_key": "pk", "is_demo": False}}
        stack(Admin(ceremony_status={"public_key": "pk"}), [style]).style_uses_ceremony("North")
        with self.assertRaises(AssertionError):
            stack(Admin(ceremony_status={"public_key": "other"}), [style]).style_uses_ceremony("North")
        with self.assertRaises(AssertionError):
            stack(Admin(ceremony_status={}), [style]).style_uses_ceremony("North")


if __name__ == "__main__":
    unittest.main()
