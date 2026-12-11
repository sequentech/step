# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Selectors and address checks of the admin browser adapter."""

import unittest

from scripts.e2e.robot.battery.admin import AdminPortal as admin


class SelectorTests(unittest.TestCase):
    def test_a_select_is_opened_by_the_id_mui_derives_from_its_name(self):
        self.assertEqual(
            admin.select_box("presentation.elections_order"),
            '[id="mui-component-select-presentation.elections_order"]',
        )

    def test_an_option_is_picked_by_its_value_in_that_select_menu(self):
        self.assertEqual(
            admin.select_option("presentation.under_vote_policy", "warn-and-alert"),
            '[id="menu-presentation.under_vote_policy"] li[role="option"]'
            '[data-value="warn-and-alert"]',
        )

    def test_text_and_switch_inputs_are_found_by_their_bound_source(self):
        self.assertEqual(
            admin.bound_input("type"), 'input[name="type"], textarea[name="type"]'
        )


class AddressTests(unittest.TestCase):
    ORIGIN = "http://127.0.0.1:3002"

    def test_a_tree_link_is_found_by_the_record_route(self):
        self.assertEqual(
            admin.tree_link("sequent_backend_contest", "c-1"),
            'a[href="/sequent_backend_contest/c-1"]',
        )

    def test_a_form_is_reached_from_the_event_down_to_its_own_level(self):
        self.assertEqual([kind for kind, _ in admin.tree_levels("event")], ["event"])
        self.assertEqual(
            [kind for kind, _ in admin.tree_levels("candidate")],
            ["event", "election", "contest", "candidate"],
        )

    def test_an_unknown_form_has_no_tree_path(self):
        with self.assertRaises(ValueError):
            admin.tree_levels("area")

    def test_the_portal_origin_ignores_path_and_query(self):
        self.assertEqual(admin.admin_origin("http://127.0.0.1:3002/x?y=1"), self.ORIGIN)

    def test_a_portal_page_is_on_the_admin_origin(self):
        self.assertTrue(
            admin.on_admin_portal(f"{self.ORIGIN}/sequent_backend_election_event", self.ORIGIN)
        )

    def test_a_realm_page_or_another_origin_is_not_the_portal(self):
        self.assertFalse(admin.on_admin_portal("http://keycloak:8090/realms/t/x", self.ORIGIN))
        self.assertFalse(admin.on_admin_portal(f"{self.ORIGIN}/realms/t/login", self.ORIGIN))


if __name__ == "__main__":
    unittest.main()
