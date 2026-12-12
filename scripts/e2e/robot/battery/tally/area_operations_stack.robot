# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    An area's tally operation as a complete election on the isolated stack counts it.
...
...              Velvet reads each area's operation from its published ballot style's
...              area_annotations.tally_operation and falls back to process-ballots-all for plurality
...              and skip-candidate-results for instant runoff
...              (packages/velvet/src/pipes/do_tally/counting_algorithm/utils.rs:207-224;
...              packages/velvet/src/pipes/do_tally/do_tally.rs:385-389). Each case overrides the
...              default of its algorithm and reads the stored results of each area. Hand count, from
...              fixed_intention.resource: North Alice, Alice, Alice, Bob; South Alice, Bob, Bob,
...              Carol>Bob, Carol>Bob. aggregate-results is refused at area level by both counting
...              algorithms (counting_algorithm/plurality_at_large.rs:134-138,
...              instant_runoff.rs:772-776); on the stack the tally is then held, the error logged on a new
...              execution of the session (packages/windmill/src/services/ceremonies/tally_session_error.rs:52-90).
Resource         fixed_intention.resource
Library          TallyStack.py
Test Teardown    Archive the election event and remove the local fixture
Test Timeout     45 minutes
Test Tags        lane-stack    scope:area.annotations

*** Test Cases ***
A plurality area set to skip candidate results stores its valid ballots without candidate totals
    [Tags]    layer:tally-behaviour
    [Documentation]    South's five ballots stay valid ballots of its stored area result, with no
    ...    candidate totals; North keeps the plurality default and stores Alice 3, Bob 1, Carol 0.
    Given a synthetic mayoral election counted by plurality-at-large
    And the areas North and South stand side by side
    And the area South setting "annotations" is {"tally_operation": "skip-candidate-results"}
    And the voters of North prefer    @{NORTH VOTERS}
    And the voters of South prefer    @{SOUTH VOTERS}
    When the full election is held and tallied
    And the ballot style published for South has "area_annotations.tally_operation" "skip-candidate-results"
    Then the stored results of South list no candidate totals and count 5 valid ballots
    And the stored results of North alone read Alice 3, Bob 1, Carol 0

An instant-runoff area set to process all ballots stores its own candidate totals
    [Tags]    layer:tally-behaviour
    [Documentation]    North's own first preferences are Alice 3, Bob 1 and Alice holds a majority;
    ...    South keeps the instant-runoff default and stores no candidate totals. The contest is
    ...    counted on all nine ballots: Carol is eliminated and her two ballots go to Bob, who wins
    ...    5 to 4 (as S6 in family_stack.robot).
    Given a synthetic mayoral election counted by instant-runoff
    And the areas North and South stand side by side
    And the area North setting "annotations" is {"tally_operation": "process-ballots-all"}
    And the voters of North prefer    @{NORTH VOTERS}
    And the voters of South prefer    @{SOUTH VOTERS}
    When the full election is held and tallied
    And the ballot style published for North has "area_annotations.tally_operation" "process-ballots-all"
    Then the stored results of North alone read Alice 3, Bob 1, Carol 0
    And the stored results of South list no candidate totals and count 5 valid ballots
    And the stored contest totals read Alice 4, Bob 5, Carol 0
    And the stored winner is Bob

A plurality area set to aggregate results holds the tally without results
    [Tags]    expected-refusal    layer:expected-refusal
    [Documentation]    The accepted counterpart is "A plurality area set to skip candidate results stores
    ...    its valid ballots without candidate totals": the same election with South's operation changed.
    Given a synthetic mayoral election counted by plurality-at-large
    And the areas North and South stand side by side
    And the area South setting "annotations" is {"tally_operation": "aggregate-results"}
    And the voters of North prefer    @{NORTH VOTERS}
    And the voters of South prefer    @{SOUTH VOTERS}
    When the full election is held and the tally started
    And the ballot style published for South has "area_annotations.tally_operation" "aggregate-results"
    Then the tally is held with a log mentioning "is not supported for PluralityAtLarge at Area level"
    And the tally stores no results

An instant-runoff area set to aggregate results holds the tally without results
    [Tags]    expected-refusal    layer:expected-refusal
    [Documentation]    The accepted counterpart is "An instant-runoff area set to process all ballots stores
    ...    its own candidate totals": the same election with North's operation changed.
    Given a synthetic mayoral election counted by instant-runoff
    And the areas North and South stand side by side
    And the area North setting "annotations" is {"tally_operation": "aggregate-results"}
    And the voters of North prefer    @{NORTH VOTERS}
    And the voters of South prefer    @{SOUTH VOTERS}
    When the full election is held and the tally started
    And the ballot style published for North has "area_annotations.tally_operation" "aggregate-results"
    Then the tally is held with a log mentioning "is not supported for InstantRunoff at Area level"
    And the tally stores no results

*** Keywords ***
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
