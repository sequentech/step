# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""What the release voting portal shows of an event's branding, read from the voter's page.

The page is the one PortalVoter opened for the case's voter. The logo is named by
what it is: the event's own address, or the platform or blank logo, recognised by
their bytes against the release files in ui-essentials/public.
"""

import base64
import urllib.parse
from pathlib import Path

from robot.api import logger
from robot.api.deco import keyword, library
from robot.libraries.BuiltIn import BuiltIn

from scripts.e2e.robot.battery.admin import framing
from scripts.e2e.robot.battery.portal import browser_session as session

ROOT = Path(__file__).resolve().parents[5]
LOGOS = {
    "the platform logo": ROOT / "packages/ui-essentials/public/Sequent_logo.svg",
    "the blank logo": ROOT / "packages/ui-essentials/public/blank_logo.svg",
}
HEADER_LOGO = ".header-logo"
APP_VERSION = ".app-version"
BRANDING_ICON = "link[rel=icon][data-page-branding]"
VOTING_TITLE = ".voting-screen .contest .candidate-item .candidate-title"
HEADER = "header.header-class"
VOTER_DETAILS = f"{HEADER} .header-actions"


def data_uri_bytes(src):
    header, _, payload = src.partition(",")
    if header.endswith(";base64"):
        return base64.b64decode(payload)
    return urllib.parse.unquote_to_bytes(payload)


def logo_name(content, known=LOGOS):
    for name, path in known.items():
        if content.strip() == path.read_bytes().strip():
            return name
    return "an unknown image"


@library(scope="TEST")
class EventBranding:
    @property
    def page(self):
        page = BuiltIn().get_library_instance("PortalVoter").page
        if page is None:
            raise AssertionError("No voter page is open")
        return page

    def _logo_src(self):
        logo = self.page.locator(HEADER_LOGO).first
        logo.wait_for(state="attached")
        return logo.get_attribute("src") or ""

    @keyword('the header logo should be the address "${address}"')
    def check_logo_address(self, address):
        actual = self._logo_src()
        if actual != address:
            raise AssertionError(f"The header logo is {actual[:120]!r}, not {address!r}")
        logger.info(f"The header logo is {address}.")

    @keyword("the header logo should be ${which:the platform logo|the blank logo}")
    def check_logo_kind(self, which):
        src = self._logo_src()
        if src.startswith("data:"):
            content = data_uri_bytes(src)
        else:
            content = self.page.request.get(urllib.parse.urljoin(self.page.url, src)).body()
        actual = logo_name(content)
        if actual != which:
            raise AssertionError(f"The header logo is {actual}, not {which}")
        logger.info(f"The header logo is {which}.")

    @keyword('the browser tab title should be "${title}"')
    def check_title(self, title):
        actual = self.page.title()
        if actual != title:
            raise AssertionError(f"The tab title is {actual!r}, not {title!r}")

    @keyword('the browser tab icon should be "${address}"')
    def check_icon(self, address):
        icons = self.page.locator(BRANDING_ICON)
        actual = icons.first.get_attribute("href") if icons.count() else None
        if actual != address:
            raise AssertionError(f"The tab icon is {actual!r}, not {address!r}")

    @keyword("the application version should be ${state:shown|hidden} by the event's styles")
    def check_version(self, state):
        display = self.page.locator(APP_VERSION).first.evaluate(
            "element => getComputedStyle(element).display"
        )
        actual = "hidden" if display == "none" else "shown"
        if actual != state:
            raise AssertionError(f"The application version is {actual} (display {display})")

    @keyword('the letter spacing of candidate ${name} should be "${value}"')
    def check_spacing(self, name, value):
        title = self.page.locator(VOTING_TITLE, has_text=name).first
        actual = title.evaluate("element => getComputedStyle(element).letterSpacing")
        if actual != value:
            raise AssertionError(f"{name}'s title has letter spacing {actual!r}, not {value!r}")
        logger.info(f"{name}'s title has letter spacing {value}.")

    @keyword('the letter spacing of candidate ${name} should not be "${value}"')
    def check_not_spacing(self, name, value):
        title = self.page.locator(VOTING_TITLE, has_text=name).first
        actual = title.evaluate("element => getComputedStyle(element).letterSpacing")
        if actual == value:
            raise AssertionError(f"{name}'s title has letter spacing {value!r}, which it must not have")
        logger.info(f"{name}'s title has letter spacing {actual}, not {value}.")

    @keyword("a screenshot of the header logo named ${shot} is saved")
    def screenshot_logo(self, shot):
        """Only the header logo, clear of the header's voter details, which are masked."""
        logo = session.the_one(self.page.locator(HEADER_LOGO), "The header logo")
        framing.clear_of(self.page, logo, VOTER_DETAILS, "header's voter details")
        session.screenshot(self.page, name=f"browser/{shot}", element=logo, mask=(VOTER_DETAILS,))

    @keyword("a screenshot of candidate ${name}'s title named ${shot} is saved")
    def screenshot_title(self, name, shot):
        """Only the candidate's title, clear of the page header, whose voter details are masked."""
        title = session.the_one(self.page.locator(VOTING_TITLE, has_text=name), f"{name}'s title")
        framing.clear_of(self.page, title, HEADER, "page header")
        session.screenshot(self.page, name=f"browser/{shot}", element=title, mask=(VOTER_DETAILS,))
