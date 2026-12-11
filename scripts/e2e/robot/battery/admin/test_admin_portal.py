# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Selectors and address checks of the admin browser adapter."""

import os
import unittest
from unittest import mock

from scripts.e2e.robot.battery.admin import AdminPortal as admin


class SelectorTests(unittest.TestCase):
    def test_a_select_is_the_combobox_of_the_innermost_form_control_holding_its_input(self):
        self.assertEqual(
            admin.select_box("presentation.elections_order"),
            'form div.MuiFormControl-root:has(input[name="presentation.elections_order"])'
            ':not(:has(div.MuiFormControl-root input[name="presentation.elections_order"]))'
            ' [role="combobox"]',
        )

    def test_a_select_is_not_looked_up_by_an_id_or_class_react_admin_derives(self):
        selector = admin.select_box("presentation.under_vote_policy")
        self.assertNotIn("mui-component-select", selector)
        self.assertNotIn("ra-input-", selector)

    def test_a_select_can_be_scoped_to_the_area_drawer_form(self):
        self.assertTrue(
            admin.select_box("description", ".MuiDrawer-paper form").startswith(".MuiDrawer-paper form ")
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

    def test_save_is_a_button_of_the_form_toolbar_react_admin_draws(self):
        self.assertEqual(admin.SAVE, 'form [role="toolbar"] button')
        self.assertNotIn("RaToolbar-root", admin.SAVE)

    def test_every_form_names_the_permission_its_save_needs(self):
        self.assertEqual(admin.SAVE_PERMISSION["candidate"], "contest-write")
        self.assertEqual(
            set(admin.SAVE_PERMISSION),
            {"event", "election", "contest", "candidate", "area", "settings"},
        )

    def test_no_scoped_selector_starts_with_its_own_scope_element(self):
        scopes = {"form": "form", "accordion": ".MuiAccordion-root", "sidebar": admin.SIDEBAR}
        inner = dict(admin.SCOPED)
        inner["sidebar"] = (*inner["sidebar"], admin.tree_link("sequent_backend_election", "e-1"))
        for scope, selectors in inner.items():
            for selector in selectors:
                with self.subTest(scope=scope, selector=selector):
                    self.assertFalse(selector.split()[0].startswith(scopes[scope]))

    def test_the_edited_form_is_filtered_by_a_toolbar_relative_to_it(self):
        self.assertEqual(admin.TOOLBAR, '[role="toolbar"]')
        self.assertEqual(admin.FORM_TOOLBAR, 'form [role="toolbar"]')

    def test_the_portal_origin_ignores_path_and_query(self):
        self.assertEqual(admin.admin_origin("http://127.0.0.1:3002/x?y=1"), self.ORIGIN)

    def test_a_portal_page_is_on_the_admin_origin(self):
        self.assertTrue(
            admin.on_admin_portal(f"{self.ORIGIN}/sequent_backend_election_event", self.ORIGIN)
        )

    def test_a_realm_page_or_another_origin_is_not_the_portal(self):
        self.assertFalse(admin.on_admin_portal("http://keycloak:8090/realms/t/x", self.ORIGIN))
        self.assertFalse(admin.on_admin_portal(f"{self.ORIGIN}/realms/t/login", self.ORIGIN))


class FakeLocator:
    def __init__(self, count=0):
        self._count = count

    def count(self):
        return self._count

    def filter(self, has=None):
        return self


class FakePage:
    def __init__(self, url, password_fields=0):
        self.url = url
        self.password_fields = password_fields

    def locator(self, selector):
        if selector == 'input[type="password"]':
            return FakeLocator(self.password_fields)
        return FakeLocator(1)


class ScreenshotTests(unittest.TestCase):
    PORTAL = "http://localhost:3002/sequent_backend_candidate/c-1"

    def portal(self, page, form="candidate"):
        adapter = admin.AdminPortal()
        adapter.page, adapter.form = page, form
        return adapter

    def test_the_name_and_masks_bind_to_their_own_parameters(self):
        page, element = FakePage(self.PORTAL), FakeLocator(1)
        with mock.patch.object(admin.session, "screenshot") as shot:
            admin.capture(page, "candidate-type-saved", element)
        shot.assert_called_once_with(
            page, name="admin-screenshots/candidate-type-saved", mask=(), element=element
        )

    def test_a_string_given_as_masks_is_refused(self):
        with mock.patch.object(admin.session, "screenshot") as shot:
            with self.assertRaisesRegex(TypeError, "not one string"):
                admin.capture(FakePage(self.PORTAL), "x", FakeLocator(1), mask="header")
        shot.assert_not_called()

    def test_only_the_edited_form_is_captured(self):
        adapter = self.portal(FakePage(self.PORTAL))
        with mock.patch.object(admin.session, "screenshot") as shot:
            adapter.screenshot("candidate-type-saved")
        self.assertIsNotNone(shot.call_args.kwargs["element"])

    def test_a_keycloak_page_is_still_refused(self):
        page = FakePage("http://keycloak:8090/realms/tenant-t/protocol/openid-connect/auth")
        adapter = self.portal(page)
        with mock.patch.dict(os.environ, {"KEYCLOAK_URL": "http://keycloak:8090/"}):
            with mock.patch.object(admin.session, "screenshot") as shot:
                with self.assertRaisesRegex(AssertionError, "No screenshot"):
                    adapter.screenshot("x")
        shot.assert_not_called()

    def test_a_page_with_a_password_field_is_still_refused(self):
        adapter = self.portal(FakePage(self.PORTAL, password_fields=1))
        with mock.patch.object(admin.session, "screenshot") as shot:
            with self.assertRaisesRegex(AssertionError, "password field"):
                adapter.screenshot("x")
        shot.assert_not_called()


if __name__ == "__main__":
    unittest.main()
