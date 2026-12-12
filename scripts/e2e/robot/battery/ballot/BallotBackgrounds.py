# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Adds one case per seeded background to the suite that imports this library.

The seed (`${BACKGROUND_SEED}`) picks BACKGROUND_COUNT backgrounds from the fixed
list of every combination of BallotAudit.BACKGROUND except the reference one.
The same seed always gives the same cases.
"""

import itertools
import random

from robot.api import logger
from robot.libraries.BuiltIn import BuiltIn

from BallotAudit import BACKGROUND, BACKGROUND_REFERENCE

DEFAULT_SEED = 1
BACKGROUND_COUNT = 4
CASE_KEYWORD = "Every voter's ballot means the same under the background"


def backgrounds(seed):
    reference = tuple(value for _, value in BACKGROUND_REFERENCE)
    pool = [
        combination
        for combination in itertools.product(*BACKGROUND.values())
        if combination != reference
    ]
    return random.Random(seed).sample(pool, BACKGROUND_COUNT)


class BallotBackgrounds:
    ROBOT_LISTENER_API_VERSION = 3
    ROBOT_LIBRARY_SCOPE = "SUITE"

    def __init__(self):
        self.ROBOT_LIBRARY_LISTENER = self
        self.added = False

    def _start_suite(self, data, result):
        if self.added:
            return
        self.added = True
        seed = int(BuiltIn().get_variable_value("${BACKGROUND_SEED}", DEFAULT_SEED))
        result.metadata["Background seed"] = str(seed)
        for row, combination in enumerate(backgrounds(seed), 1):
            values = dict(zip(BACKGROUND, combination))
            described = ", ".join(f"{name} {value}" for name, value in values.items())
            test = data.tests.create(
                name=(
                    f"Seed {seed} background {row}: "
                    f"every voter's ballot means the same with {described}"
                ),
                tags=[
                    "lane-core", "family:ballot-background", "layer:core-library", f"seed:{seed}"
                ],
            )
            test.body.create_keyword(
                name=CASE_KEYWORD, args=[f"{name}={value}" for name, value in values.items()]
            )
        logger.info(f"Background seed {seed}; replay with --variable BACKGROUND_SEED:{seed}")
