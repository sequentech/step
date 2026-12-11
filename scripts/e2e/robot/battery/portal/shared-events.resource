# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Cases that read their own election inside a shared event. The suite that uses
...              these defines `The <name> event`, the fixture steps of that event; it is
...              imported, keyed and published once per run (see README.md, "Shared events").
Library          BallotLayout.py
Library          BallotBehaviour.py
Library          PortalVoter.py


*** Keywords ***
The "${title}" election of the shared ${name} event
    [Documentation]    A case that finds the event failed fails with the reason. The case's voter
    ...                is the event's only voter, in a fresh browser.
    The shared ${name} event is prepared for "${title}"
    A fresh browser session is opened for the voter

The voter opens the ballot of "${title}"
    The voter signs in to the voting portal
    The voter opens the election "${title}"
    The voter starts voting

The voter reaches the start screen of "${title}"
    The voter signs in to the voting portal
    The voter opens the election "${title}"
