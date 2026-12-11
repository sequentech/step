# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    The configuration a tally session records when the administrator starts it.
...
...              create_tally_ceremony (windmill/src/services/ceremonies/tally_ceremony.rs:412-567)
...              copies the event's encryption, decoded-ballot, delegation and weighting policies
...              into the session, keeps the report settings the administrator passes, and refuses
...              voter-weighted tallies that other settings would contradict. Each refusal has the
...              valid voter-weighted control "The stored tally configuration keeps voter-weighted voting and its weight batch count".
Library          TallyStack.py
Test Teardown    Archive the election event and remove the local fixture
Test Timeout     30 minutes
Test Tags        lane-stack    scope:tally.configuration

*** Test Cases ***
The stored tally configuration keeps the fixture's policies and the administrator's report settings
    [Tags]    layer:service-behaviour
    Given a published mayoral election
    When the administrator starts the tally with the configuration
    ...    report_content_template_id=battery-results-template    consolidated_report_policy=generate
    Then the recorded tally configuration has
    ...    contest_encryption_policy=single-contest    decoded_ballots_inclusion_policy=not-included
    ...    delegated_voting_policy=disabled    weighted_voting_policy=disabled-weighted-voting
    ...    vote_weight_batches=null    report_content_template_id=battery-results-template
    ...    consolidated_report_policy=generate

The stored tally configuration keeps the other value of every event policy
    [Tags]    layer:service-behaviour
    Given a mayoral election with the event settings
    ...    presentation.contest_encryption_policy=multiple-contests
    ...    presentation.decoded_ballot_inclusion_policy=included
    ...    presentation.delegated_voting_policy=enabled
    ...    presentation.weighted_voting_policy=areas-weighted-voting
    When the administrator starts the tally with the configuration    consolidated_report_policy=do-not-generate
    Then the recorded tally configuration has
    ...    contest_encryption_policy=multiple-contests    decoded_ballots_inclusion_policy=included
    ...    delegated_voting_policy=enabled    weighted_voting_policy=areas-weighted-voting
    ...    vote_weight_batches=null    consolidated_report_policy=do-not-generate
    ...    report_content_template_id=null

The stored tally configuration keeps voter-weighted voting and its weight batch count
    [Tags]    layer:service-behaviour
    Given a mayoral election with the event settings    presentation.weighted_voting_policy=voters-weighted-voting
    When the administrator starts the tally with the configuration
    Then the recorded tally configuration has    weighted_voting_policy=voters-weighted-voting    vote_weight_batches=32

The tally service refuses voter-weighted voting together with delegated voting
    [Tags]    expected-refusal    layer:expected-refusal
    Given a mayoral election with the event settings    presentation.weighted_voting_policy=voters-weighted-voting
    ...    presentation.delegated_voting_policy=enabled
    When the administrator tries to start the tally
    Then the tally should be refused mentioning "Delegated voting and voter-weighted voting cannot both be enabled"

The tally service refuses voter-weighted voting when decoded ballots are published
    [Tags]    expected-refusal    layer:expected-refusal
    Given a mayoral election with the event settings    presentation.weighted_voting_policy=voters-weighted-voting
    ...    presentation.decoded_ballot_inclusion_policy=included
    When the administrator tries to start the tally
    Then the tally should be refused mentioning "Decoded ballots cannot be included in the results"

The tally service refuses voter-weighted voting while a published area still carries a weight
    [Tags]    expected-refusal    scope:area.annotations    layer:expected-refusal
    Given a synthetic mayoral election counted by plurality-at-large
    And the areas North and South stand side by side
    And North carries the area weight 3
    And the event setting "presentation.weighted_voting_policy" is voters-weighted-voting
    When the administrator imports the election event
    And the administrator prepares the election and opens online voting
    And the administrator tries to start the tally
    Then the tally should be refused mentioning "still carry an area weight"

The tally service refuses voter-weighted voting for an instant-runoff contest
    [Tags]    expected-refusal    layer:expected-refusal
    Given a synthetic mayoral election counted by instant-runoff
    And the areas North and South stand side by side
    And the event setting "presentation.weighted_voting_policy" is voters-weighted-voting
    When the administrator imports the election event
    And the administrator prepares the election and opens online voting
    And the administrator tries to start the tally
    Then the tally should be refused mentioning "only supports the plurality-at-large counting algorithm"

The tally service refuses voter-weighted voting while an approved paper count exists
    [Tags]    expected-refusal    scope:tally_sheet    layer:expected-refusal
    Given a mayoral election with the event settings    presentation.weighted_voting_policy=voters-weighted-voting
    And a clerk enters the South PAPER tally sheet for South counting    Alice=0    Bob=2    Carol=0
    And a supervisor approves the South tally sheet
    When the administrator tries to start the tally
    Then the tally should be refused mentioning "Approved tally sheets cannot be counted when voter-weighted voting is enabled"

*** Keywords ***
A published mayoral election
    A mayoral election with the event settings

A mayoral election with the event settings
    [Arguments]    &{settings}
    A synthetic mayoral election counted by plurality-at-large
    The areas North and South stand side by side
    FOR    ${path}    ${value}    IN    &{settings}
        The event setting "${path}" is ${value}
    END
    The administrator imports the election event
    The administrator prepares the election and opens online voting
