# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""The seeded background of the cross-background tally scenario.

Five persisted area settings that the release tally does not read for a plurality count of
areas side by side. A seed picks one level of each; the same seed always gives the same
background. The votes and the expected tally are written in background_stack.robot and do not
depend on the background.
"""

import random

DEFAULT_SEED = 1
SEED_VARIABLE = "BACKGROUND_SEED"

# (area setting path, levels). A level of None leaves the setting out of the import.
BACKGROUND = (
    ("type", ("ward", "district")),
    ("description", ("North and South ward", "Electoral area")),
    ("labels", ('{"district": "north"}', '{"region": "west", "office": "mayor"}')),
    ("presentation.allow_early_voting", ("allow_early_voting", "no_early_voting")),
    ("annotations", (None, '{"tally_operation": "process-ballots-all"}')),
)


def background(seed):
    """One level of each setting, chosen by `seed` alone."""
    chooser = random.Random(int(seed))
    return {path: chooser.choice(levels) for path, levels in BACKGROUND}


def describe(chosen):
    return ", ".join(f"{path} {'left out' if value is None else value}" for path, value in chosen.items())


CASE = "A seeded background of five area settings leaves the mayoral tally unchanged"
SUITE = "scripts/e2e/robot/battery/tally/background_stack.robot"


def replay_command(seed):
    """Run against a stack whose environment run.sh exported (see README.md)."""
    return (
        f"python3 -m robot --pythonpath . --variable {SEED_VARIABLE}:{int(seed)} "
        f"--test '{CASE}' {SUITE}"
    )
