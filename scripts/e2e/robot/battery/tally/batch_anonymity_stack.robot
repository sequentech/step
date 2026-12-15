# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    The event's batch anonymity policy as a complete election on the isolated stack meets it.
...
...              Every tally extracts each area's ballots in batches; a batch that holds the ballots of
...              fewer than five voters is small (packages/sequent-core/src/types/keycloak.rs:92;
...              packages/windmill/src/services/ceremonies/batch_anonymity.rs:59-62). Under warn the
...              tally only logs it; under refuse the area's ballots are not extracted and the tally is
...              held (batch_anonymity.rs:114-140; tally_boards.rs:893-915). The session records the
...              event's policy (packages/windmill/src/services/ceremonies/tally_ceremony.rs:557-596).
...              Hand count, from fixed_intention.resource: North Alice, Alice, Alice, Bob (four
...              voters); South Alice, Bob, Bob, Carol, Carol (five voters).
Resource         fixed_intention.resource
Library          TallyStack.py
Test Teardown    Archive the election event and remove the local fixture
Test Timeout     45 minutes
Test Tags        lane-stack    layer:tally-behaviour    scope:tally.configuration    product:ovcs

*** Test Cases ***
Under the warn policy an area of four voters is counted
    Given the mayoral election under the batch anonymity policy warn
    And the voters of North prefer    @{NORTH VOTERS}
    And the voters of South prefer    @{SOUTH VOTERS}
    When the full election is held and tallied
    Then the recorded tally configuration has    batch_anonymity_policy=warn
    And the stored contest totals read Alice 4, Bob 3, Carol 2
    And the stored winner is Alice
    And the stored results of North alone read Alice 3, Bob 1, Carol 0

Under the refuse policy an area of four voters holds the tally without results
    Given the mayoral election under the batch anonymity policy refuse
    And the voters of North prefer    @{NORTH VOTERS}
    And the voters of South prefer    @{SOUTH VOTERS}
    When the full election is held and the tally started
    Then the recorded tally configuration has    batch_anonymity_policy=refuse
    And the tally is held refusing the ballots of North from 4 voters
    And the tally stores no results

Under the refuse policy areas of five voters each are counted
    [Documentation]    North gets a fifth voter, for Carol: North Alice 3, Bob 1, Carol 1;
    ...    South Alice 1, Bob 2, Carol 2; contest Alice 4, Bob 3, Carol 3.
    Given the mayoral election under the batch anonymity policy refuse
    And the voters of North prefer    @{NORTH VOTERS}    Carol
    And the voters of South prefer    @{SOUTH VOTERS}
    When the full election is held and tallied
    Then the recorded tally configuration has    batch_anonymity_policy=refuse
    And the stored contest totals read Alice 4, Bob 3, Carol 3
    And the stored winner is Alice
    And the stored results of North alone read Alice 3, Bob 1, Carol 1
    And the stored results of South alone read Alice 1, Bob 2, Carol 2

*** Keywords ***
The mayoral election under the batch anonymity policy ${policy}
    A synthetic mayoral election counted by plurality-at-large
    The areas North and South stand side by side
    The event setting "presentation.batch_anonymity_policy" is ${policy}

The full election is prepared and voted
    The administrator imports the election event
    The effective configuration is recorded in the log
    The trustees complete the automatic key ceremony
    The administrator publishes the ballot
    The administrator sets online voting to OPEN
    Every voter casts their preference

The full election is held and tallied
    The full election is prepared and voted
    The administrator closes voting and completes the tally

The full election is held and the tally started
    The full election is prepared and voted
    The administrator closes voting and starts the tally
