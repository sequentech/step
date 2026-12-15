# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""The branding observer recognises the release logos by their bytes."""

import base64
import os
import urllib.parse
import unittest
from unittest import mock

from scripts.e2e.robot.battery.event import EventBranding as branding


class LinkTests(unittest.TestCase):
    def test_the_published_image_must_be_on_the_correct_row(self):
        branding.check_links("Alice", [], ["https://portal/portrait.png"], "none", "/portrait.png")
        for links, photos in [(["/profile"], []), ([], []), ([], ["/wrong.png"]), ([], ["/portrait.png", "/x"])]:
            with self.assertRaises(AssertionError):
                branding.check_links("Alice", links, photos, "none", "/portrait.png")

    def test_an_address_without_the_link_title_offers_no_link(self):
        branding.check_links("Carol", [], [], "none", "none")
        with self.assertRaises(AssertionError):
            branding.check_links("Carol", ["https://example.invalid"], [], "none", "none")


class LogoTests(unittest.TestCase):
    def test_both_release_logo_files_exist_and_differ(self):
        platform, blank = (path.read_bytes() for path in branding.LOGOS.values())
        self.assertTrue(platform and blank)
        self.assertNotEqual(platform, blank)

    def test_an_inlined_base64_logo_is_recognised(self):
        blank = branding.LOGOS["the blank logo"].read_bytes()
        src = "data:image/svg+xml;base64," + base64.b64encode(blank).decode()
        self.assertEqual(branding.logo_name(branding.data_uri_bytes(src)), "the blank logo")

    def test_an_inlined_url_encoded_logo_is_recognised(self):
        platform = branding.LOGOS["the platform logo"].read_bytes()
        src = "data:image/svg+xml," + urllib.parse.quote(platform)
        self.assertEqual(branding.logo_name(branding.data_uri_bytes(src)), "the platform logo")

    def test_any_other_image_is_unknown(self):
        self.assertEqual(branding.logo_name(b"<svg/>"), "an unknown image")



class Captured:
    def count(self):
        return 1


class CapturePage:
    def __init__(self):
        self.selectors = []

    def locator(self, selector, has_text=None):
        self.selectors.append(selector)
        return Captured()


class BrandingScreenshotTests(unittest.TestCase):
    def shoot(self, keyword, *args):
        library = branding.EventBranding()
        page = CapturePage()
        with mock.patch.object(branding, "BuiltIn") as builtin:
            builtin.return_value.get_library_instance.return_value.page = page
            with mock.patch.object(branding.framing, "clear_of") as framed:
                with mock.patch.object(branding.session, "screenshot") as shot:
                    getattr(library, keyword)(*args)
        return framed, shot

    def test_the_logo_is_kept_clear_of_the_voter_details_which_are_masked(self):
        framed, shot = self.shoot("screenshot_logo", "logo")
        self.assertEqual(framed.call_args.args[2], branding.VOTER_DETAILS)
        self.assertEqual(shot.call_args.kwargs["mask"], (branding.VOTER_DETAILS,))

    def test_a_title_is_kept_clear_of_the_page_header(self):
        framed, shot = self.shoot("screenshot_title", "Alice", "title")
        self.assertEqual(framed.call_args.args[2], branding.HEADER)
        self.assertIs(framed.call_args.args[1], shot.call_args.kwargs["element"])



class Title:
    def __init__(self, spacing):
        self.spacing = spacing

    @property
    def first(self):
        return self

    def evaluate(self, script):
        return self.spacing


class SpacingPage:
    def __init__(self, spacing):
        self.spacing = spacing

    def locator(self, selector, has_text=None):
        return Title(self.spacing)


class SpacingTests(unittest.TestCase):
    def check(self, keyword, shown, value):
        library = branding.EventBranding()
        with mock.patch.object(branding, "BuiltIn") as builtin:
            builtin.return_value.get_library_instance.return_value.page = SpacingPage(shown)
            getattr(library, keyword)("Alice", value)

    def test_the_spacing_shown_must_equal_the_expected_value(self):
        self.check("check_spacing", "0.15008px", "0.15008px")
        with self.assertRaises(AssertionError):
            self.check("check_spacing", "0.15008px", "normal")

    def test_a_spacing_that_must_not_be_shown_fails_when_it_is(self):
        self.check("check_not_spacing", "0.15008px", "7px")
        with self.assertRaisesRegex(AssertionError, "7px"):
            self.check("check_not_spacing", "7px", "7px")


class Icons:
    def __init__(self, hrefs):
        self.hrefs = hrefs

    def count(self):
        return len(self.hrefs)

    @property
    def first(self):
        return self

    def get_attribute(self, name):
        return self.hrefs[0]


class TabPage:
    def __init__(self, title="", icons=(), display="block"):
        self._title, self.icons, self.display = title, list(icons), display

    def title(self):
        return self._title

    def locator(self, selector, has_text=None):
        return Icons(self.icons) if selector == branding.BRANDING_ICON else Title(self.display)


class ReleaseTabTests(unittest.TestCase):
    """Release 10.1 tab title, tab icon and version keywords (pageBranding.ts)."""

    def check(self, page, keyword, *arguments):
        library = branding.EventBranding()
        with mock.patch.object(branding, "BuiltIn") as builtin:
            builtin.return_value.get_library_instance.return_value.page = page
            getattr(library, keyword)(*arguments)

    def test_the_tab_title_must_be_the_event_title(self):
        self.check(TabPage(title="Robot Council Vote 2026"), "check_title", "Robot Council Vote 2026")
        with self.assertRaises(AssertionError):
            self.check(TabPage(title="Voting portal"), "check_title", "Robot Council Vote 2026")

    def test_the_tab_icon_is_the_first_branding_icon_and_none_without_one(self):
        self.check(TabPage(icons=["/favicon-96x96.png", "/favicon.svg"]), "check_icon", "/favicon-96x96.png")
        with self.assertRaises(AssertionError):
            self.check(TabPage(icons=[]), "check_icon", "data:,")

    def test_a_version_without_display_is_hidden(self):
        self.check(TabPage(display="none"), "check_version", "hidden")
        self.check(TabPage(display="block"), "check_version", "shown")
        with self.assertRaises(AssertionError):
            self.check(TabPage(display="none"), "check_version", "shown")


class VotingTitleTests(unittest.TestCase):
    def test_each_product_reads_its_own_voting_screen(self):
        with mock.patch.dict(os.environ, {"STEP_E2E_PRODUCT": "ovcs"}):
            self.assertEqual(branding.voting_title(), ".candidate-item .candidate-title")
        with mock.patch.dict(os.environ, {"STEP_E2E_PRODUCT": "release-10.1"}):
            self.assertEqual(branding.voting_title(), ".voting-screen .contest .candidate-item .candidate-title")


if __name__ == "__main__":
    unittest.main()
