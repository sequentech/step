# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Run-wide events shared by browser cases: one import, key ceremony and publication each.

`building` is the event being authored while its Robot keyword runs; fixture keywords write
to it instead of the case's own event. `ready` holds the imported events by name and
`failed` the reason an event could not be prepared, so every case that needs it fails with
that reason instead of preparing it again.
"""

import atexit

building = None
ready = {}
failed = {}

# What a case copies from a shared event into its own BatteryElection instance.
ATTRIBUTES = ("event", "elections", "contest", "names", "document", "tag", "electorate", "voters", "overlay")


def target(case_election):
    """The event fixture keywords write to: the shared one being built, else the case's own."""
    return building if building is not None else case_election


def _cleanup():
    for election in ready.values():
        election.cleanup()


atexit.register(_cleanup)
