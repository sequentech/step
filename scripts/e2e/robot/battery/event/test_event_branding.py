# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""The branding observer recognises the release logos by their bytes."""

import base64
import urllib.parse
import unittest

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


if __name__ == "__main__":
    unittest.main()
