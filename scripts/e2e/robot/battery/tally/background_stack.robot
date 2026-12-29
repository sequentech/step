# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    One complete election whose areas carry a seeded background of five area settings.
...
...              ${BACKGROUND_SEED} (default 1) picks one level of each of five persisted area settings
...              (step-robot's TallyStack): type, description, labels, early voting, and the area tally
...              operation left out or set to process-ballots-all, its plurality default
...              (docs/docusaurus/docs/07-developers/07-velvet/03-tally.md:150-153). None of them is read
...              by the plurality count of areas side by side, so the fixed voters of
...              fixed_intention.resource must give the same hand-counted tally under every background:
...              North Alice 3, Bob 1; South Alice 1, Bob 2, Carol 2; contest Alice 4, Bob 3, Carol 2.
...              The log prints the background and the command that replays it.
Resource         fixed_intention.resource
Library          TallyStack
Test Teardown    Archive the election event and remove the local fixture
Test Timeout     30 minutes
Test Tags        lane-stack    layer:import-persistence-publication-contract    scope:area    scope:area.presentation    scope:area.annotations

*** Variables ***
${BACKGROUND_SEED}    1

*** Test Cases ***
A seeded background of five area settings leaves the mayoral tally unchanged
    Given a synthetic mayoral election counted by plurality-at-large
    And the areas North and South stand side by side
    And North and South carry the seeded background
    And the voters of North prefer    @{NORTH VOTERS}
    And the voters of South prefer    @{SOUTH VOTERS}
    When the administrator imports the election event
    And the stored areas keep the seeded background
    And the trustees complete the automatic key ceremony
    And the administrator publishes the ballot
    And the administrator sets online voting to OPEN
    And every voter casts their preference
    And the administrator closes voting and completes the tally
    Then the stored contest totals read Alice 4, Bob 3, Carol 2
    And the stored winner is Alice
    And the stored results of North alone read Alice 3, Bob 1, Carol 0
    And the stored results of South alone read Alice 1, Bob 2, Carol 2
