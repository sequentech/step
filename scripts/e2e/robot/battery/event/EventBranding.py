# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""What the voting portal shows of an event's branding, read from the voter's page.

The page is the one PortalVoter opened for the case's voter. The logo is named by
what it is: the event's own address, or the platform or blank logo, recognised by
their bytes against the files in ui-essentials/public. The browser tab title and icon
and the platform branding policy are release 10.1 settings (ui-core
services/pageBranding.ts on that branch); their keywords serve only its cases.
"""

import base64
import urllib.parse
from pathlib import Path

from robot.api import logger
from robot.api.deco import keyword, library
from robot.libraries.BuiltIn import BuiltIn

from scripts.e2e.robot.battery.admin import framing
from scripts.e2e.robot.battery.common.product import is_ovcs
from scripts.e2e.robot.battery.portal import browser_session as session

ROOT = Path(__file__).resolve().parents[5]
LOGOS = {
    "the platform logo": ROOT / "packages/ui-essentials/public/Sequent_logo.svg",
    "the blank logo": ROOT / "packages/ui-essentials/public/blank_logo.svg",
}
HEADER_LOGO = ".header-logo"
# Release 10.1: ui-essentials components/Version/Version.tsx, hidden by
# voting-portal components/EventBranding/EventBranding.tsx under platform_branding_policy hide.
APP_VERSION = ".app-version"
# Release 10.1: ui-core services/pageBranding.ts marks the tab icons it writes.
BRANDING_ICON = "link[rel=icon][data-page-branding]"
# OVCS: ui-essentials/src/components/Candidate/Candidate.tsx:220,225. Release 10.1 names the
# voting screen's own contest (voting-portal routes/VotingScreen.tsx:654, components/Question/Question.tsx:361).
VOTING_TITLES = {
    True: ".candidate-item .candidate-title",
    False: ".voting-screen .contest .candidate-item .candidate-title",
}
HEADER = "header.header-class"
VOTER_DETAILS = f"{HEADER} .header-actions"


def data_uri_bytes(src):
    header, _, payload = src.partition(",")
    if header.endswith(";base64"):
        return base64.b64decode(payload)
    return urllib.parse.unquote_to_bytes(payload)


def voting_title():
    """The selector of a candidate title on the voting screen of this product's portal."""
    return VOTING_TITLES[is_ovcs()]


def logo_name(content, known=LOGOS):
    for name, path in known.items():
        if content.strip() == path.read_bytes().strip():
            return name
    return "an unknown image"


def check_links(name, links, photos, link, photo):
    """Compare only the image path because publication may add the document origin."""
    if links != ([] if link == "none" else [link]):
        raise AssertionError(f"{name} should offer {link} as a link, found {links}")
    paths = [urllib.parse.urlsplit(src).path for src in photos]
    if paths != ([] if photo == "none" else [photo]):
        raise AssertionError(f"{name} should show {photo} as an image, found {paths}")


@library(scope="TEST")
class EventBranding:
    @property
    def page(self):
        page = BuiltIn().get_library_instance("PortalVoter").page
        if page is None:
            raise AssertionError("No voter page is open")
        return page

    @keyword("the language menu should offer")
    def check_languages(self, *expected):
        self.page.locator("#lang-button").click()
        options = self.page.get_by_role("menuitemradio")
        options.first.wait_for()
        codes = [option.get_attribute("lang") for option in options.all()]
        self.page.keyboard.press("Escape")
        options.first.wait_for(state="hidden")
        if codes != list(expected):
            raise AssertionError(f"Expected languages {expected}, found {codes}")

    @keyword('the information link and picture for ${name} should be')
    def check_candidate(self, name, link, photo):
        title = self.page.locator(".candidate-title", has_text=name)
        row = self.page.locator(".candidate-item", has=title)
        row.wait_for()
        links = [item.get_attribute("href") for item in row.locator("a.candidate-link").all()]
        photos = [item.get_attribute("src") for item in row.locator("img.candidate-image").all()]
        check_links(name, links, photos, link, photo)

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
        logger.info(f"The tab title is {title!r}.")

    @keyword('the browser tab icon should be "${address}"')
    def check_icon(self, address):
        """The first icon link the portal wrote for the event (pageBranding.ts pageHeadLinks)."""
        icons = self.page.locator(BRANDING_ICON)
        actual = icons.first.get_attribute("href") if icons.count() else None
        if actual != address:
            raise AssertionError(f"The tab icon is {actual!r}, not {address!r}")
        logger.info(f"The tab icon is {address!r}.")

    @keyword("the application version should be ${state:shown|hidden} by the event's styles")
    def check_version(self, state):
        display = self.page.locator(APP_VERSION).first.evaluate("element => getComputedStyle(element).display")
        actual = "hidden" if display == "none" else "shown"
        if actual != state:
            raise AssertionError(f"The application version is {actual} (display {display})")
        logger.info(f"The application version is {state}.")

    @keyword('the letter spacing of candidate ${name} should be "${value}"')
    def check_spacing(self, name, value):
        title = self.page.locator(voting_title(), has_text=name).first
        actual = title.evaluate("element => getComputedStyle(element).letterSpacing")
        if actual != value:
            raise AssertionError(f"{name}'s title has letter spacing {actual!r}, not {value!r}")
        logger.info(f"{name}'s title has letter spacing {value}.")

    @keyword('the letter spacing of candidate ${name} should not be "${value}"')
    def check_not_spacing(self, name, value):
        title = self.page.locator(voting_title(), has_text=name).first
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
        title = session.the_one(self.page.locator(voting_title(), has_text=name), f"{name}'s title")
        framing.clear_of(self.page, title, HEADER, "page header")
        session.screenshot(self.page, name=f"browser/{shot}", element=title, mask=(VOTER_DETAILS,))
