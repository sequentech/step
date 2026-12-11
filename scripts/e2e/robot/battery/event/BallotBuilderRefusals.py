# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""The reason the release ballot style builder gives for an event or candidate setting.

The builder is sequent-core create_ballot_style, run through the battery_rules example
by ElectionRules. It reads the event presentation with the same typed structs the
import writes through and reports serde's reason; for the event presentation it is
quoted in Rust's debug form, so escaped quotes are read as plain ones.
"""

from robot.api import logger
from robot.api.deco import keyword, library
from robot.libraries.BuiltIn import BuiltIn


def plain(text):
    return text.replace('\\"', '"')


@library(scope="TEST")
class BallotBuilderRefusals:
    @keyword('the release ballot style builder should refuse it because "${reason}"')
    def refused_because(self, reason):
        rules = BuiltIn().get_library_instance("ElectionRules")
        if rules.published is None:
            rules.publish()
        refused = rules.published.get("refused")
        if refused is None:
            raise AssertionError("The release ballot style builder accepted the setting")
        if reason not in plain(refused):
            raise AssertionError(f"Refusal {refused[:600]!r} does not mention {reason!r}")
        logger.info(f"The release ballot style builder refused it: {plain(refused)[:600]}")
