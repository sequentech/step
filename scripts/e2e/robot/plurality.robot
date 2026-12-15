# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Five voters may choose up to two council members each.
Library          PluralityElection.py
Test Teardown    Remove the local voter fixture and CLI session
Test Tags        smoke    plurality-at-large    online    automatic-ceremonies

*** Variables ***
${ELECTORATE}    5

*** Test Cases ***
Five ballots elect two council members
    Given a two-seat plurality-at-large election with ${ELECTORATE} eligible voters
    And the import should keep the area, the area's contest, the titles and a revote limit of 1
    When two trustees complete the automatic key ceremony
    And the administrator publishes the ballot and opens online voting
    And five different voters cast these ballots    Alice,Bob    Alice,Bob    Alice,Carol    Bob    Alice
    Then every receipt should name the event, hold the submitted ciphertext and carry a cast signature
    When the administrator closes voting and completes the tally
    Then there should be 5 valid ballots, 0 blank ballots and 0 invalid ballots
    And the candidate totals should be    Alice=4    Bob=3    Carol=1
    And the elected candidates in order should be    Alice    Bob
