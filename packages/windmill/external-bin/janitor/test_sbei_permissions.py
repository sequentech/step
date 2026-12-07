# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
import json
import os
import unittest

TEMPLATE = os.path.join(os.path.dirname(__file__), "templates", "COMELEC", "keycloakAdmin.hbs")


def group_roles(name):
    with open(TEMPLATE) as handle:
        groups = json.load(handle)["groups"]
    return next(group for group in groups if group["name"] == name)["realmRoles"]


class SbeiPermissionsTest(unittest.TestCase):
    def test_sbei_sees_the_tally_back_button(self):
        # meta#15615: inspectors need the Back button on the tally ceremony.
        self.assertIn("election-event-tally-back-button", group_roles("sbei"))
        self.assertIn("election-event-tally-back-button", group_roles("admin"))

    def test_the_inspectors_sign_the_vvpat(self):
        # meta#15669: the VVPAT is signed by the inspectors (SBEI); the
        # admin group holds every signing permission, as for every action.
        self.assertIn("sign-generate-vvpat", group_roles("sbei"))
        with open(TEMPLATE) as handle:
            groups = json.load(handle)["groups"]
        signers = [g["name"] for g in groups if "sign-generate-vvpat" in g["realmRoles"]]
        self.assertEqual(sorted(signers), ["admin", "sbei"])

    def test_admins_publish_the_whole_event(self):
        # meta#15827: the event-level Generate Publication needs publish-write.
        self.assertIn("publish-write", group_roles("admin"))
        self.assertIn("publish-election-write", group_roles("admin"))

    def test_other_groups_publish_one_election_at_a_time(self):
        # meta#15449: every other group's Publish is one election's own.
        with open(TEMPLATE) as handle:
            groups = json.load(handle)["groups"]
        whole = [g["name"] for g in groups if "publish-write" in g["realmRoles"]]
        self.assertEqual(whole, ["admin"])
        for name in ["admin-light", "admin-lockdown", "sbei"]:
            self.assertIn("publish-election-write", group_roles(name))


if __name__ == "__main__":
    unittest.main()
