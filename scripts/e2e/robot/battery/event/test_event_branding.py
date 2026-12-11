# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""The branding observer recognises the release logos by their bytes."""

import base64
import urllib.parse
import unittest
from unittest import mock

from scripts.e2e.robot.battery.event import EventBranding as branding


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


if __name__ == "__main__":
    unittest.main()
