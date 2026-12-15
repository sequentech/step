# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    The configuration a tally session records when the administrator starts it.
...
...              create_tally_ceremony_with (packages/windmill/src/services/ceremonies/tally_ceremony.rs:525-596)
...              copies the event's encryption, decoded-ballot, delegation, weighting and batch anonymity
...              policies into the session over whatever the request carries, keeps the report settings
...              the administrator passes, and refuses voter-weighted tallies that other settings would
...              contradict (packages/windmill/src/domain/tally_creation.rs:27-168). Each refusal has the
...              valid voter-weighted control "The stored tally configuration keeps voter-weighted voting",
...              and voter-weighted voting has its counted effect in "A vote weight of 3 under voter-weighted
...              voting counts each North ballot three times". OVCS records no vote_weight_batches;
...              release 10.1 records the weight batch count of a voter-weighted session
...              (windmill services/ceremonies/tally_ceremony.rs:563-565) and has no batch anonymity
...              policy, so there the recorded configuration must carry no batch_anonymity_policy.
Resource         fixed_intention.resource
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
    ...    batch_anonymity_policy=warn    report_content_template_id=battery-results-template
    ...    consolidated_report_policy=generate

The stored tally configuration keeps the other value of every event policy
    [Tags]    layer:service-behaviour
    Given a mayoral election with the event settings
    ...    presentation.contest_encryption_policy=multiple-contests
    ...    presentation.decoded_ballot_inclusion_policy=included
    ...    presentation.delegated_voting_policy=enabled
    ...    presentation.weighted_voting_policy=areas-weighted-voting
    ...    presentation.batch_anonymity_policy=refuse
    When the administrator starts the tally with the configuration    consolidated_report_policy=do-not-generate
    Then the recorded tally configuration has
    ...    contest_encryption_policy=multiple-contests    decoded_ballots_inclusion_policy=included
    ...    delegated_voting_policy=enabled    weighted_voting_policy=areas-weighted-voting
    ...    batch_anonymity_policy=refuse    consolidated_report_policy=do-not-generate
    ...    report_content_template_id=null

The stored tally configuration takes every event policy from the event, not from the request
    [Tags]    layer:service-behaviour
    Given a published mayoral election
    When the administrator starts the tally with the configuration
    ...    contest_encryption_policy=multiple-contests    decoded_ballots_inclusion_policy=included
    ...    delegated_voting_policy=enabled    weighted_voting_policy=voters-weighted-voting
    ...    batch_anonymity_policy=refuse
    Then the recorded tally configuration has
    ...    contest_encryption_policy=single-contest    decoded_ballots_inclusion_policy=not-included
    ...    delegated_voting_policy=disabled    weighted_voting_policy=disabled-weighted-voting
    ...    batch_anonymity_policy=warn

The stored tally configuration keeps voter-weighted voting
    [Tags]    layer:service-behaviour
    Given a mayoral election with the event settings    presentation.weighted_voting_policy=voters-weighted-voting
    When the administrator starts the tally with the configuration
    Then the recorded tally configuration has    weighted_voting_policy=voters-weighted-voting

The stored tally configuration keeps voter-weighted voting and its weight batch count
    [Tags]    layer:service-behaviour    product:release-10.1
    Given a mayoral election with the event settings    presentation.weighted_voting_policy=voters-weighted-voting
    When the administrator starts the tally with the configuration
    Then the recorded tally configuration has    weighted_voting_policy=voters-weighted-voting    vote_weight_batches=32

A vote weight of 3 under voter-weighted voting counts each North ballot three times
    [Tags]    layer:tally-behaviour    scope:area
    [Documentation]    Hand count: North's four ballots (Alice, Alice, Alice, Bob) weigh 3 each and South's
    ...    five weigh 1: North Alice 9, Bob 3; South Alice 1, Bob 2, Carol 2; contest Alice 10, Bob 5,
    ...    Carol 2. The same figures as North's area weight of 3 in F04, reached through each voter's
    ...    weight instead (packages/windmill/src/services/ceremonies/tally_boards.rs:862-889).
    Given a synthetic mayoral election counted by plurality-at-large
    And the areas North and South stand side by side
    And the voters of North prefer    @{NORTH VOTERS}
    And the voters of South prefer    @{SOUTH VOTERS}
    And the voters of North carry the vote weight 3
    When the administrator imports the election event
    And the effective configuration is recorded in the log
    And the trustees complete the automatic key ceremony
    And the administrator publishes the ballot
    And the ballot style published for North has "area_annotations" null
    And the administrator sets online voting to OPEN
    And every voter casts their preference
    And the administrator closes voting and completes the tally
    Then the recorded tally configuration has    weighted_voting_policy=voters-weighted-voting
    ...    decoded_ballots_inclusion_policy=not-included
    And the stored contest totals read Alice 10, Bob 5, Carol 2
    And the stored winner is Alice
    And the stored results of North alone read Alice 9, Bob 3, Carol 0
    And the stored results of South alone read Alice 1, Bob 2, Carol 2

Without voter-weighted voting each North ballot counts once whatever its voter's vote weight
    [Tags]    layer:tally-behaviour    scope:area
    [Documentation]    The census gives North's voters the vote weight 3, but the event keeps
    ...    disabled-weighted-voting, so the tally reads no multiplicity column
    ...    (packages/windmill/src/services/ballot_box_seal/mod.rs:477-495) and counts each ballot once:
    ...    contest Alice 4, Bob 3, Carol 2; North Alice 3, Bob 1, Carol 0. The control of
    ...    "A vote weight of 3 under voter-weighted voting counts each North ballot three times".
    Given a synthetic mayoral election counted by plurality-at-large
    And the areas North and South stand side by side
    And the voters of North prefer    @{NORTH VOTERS}
    And the voters of South prefer    @{SOUTH VOTERS}
    And the voters of North carry the vote weight 3
    And the event setting "presentation.weighted_voting_policy" is disabled-weighted-voting
    When the administrator imports the election event
    And the effective configuration is recorded in the log
    And the trustees complete the automatic key ceremony
    And the administrator publishes the ballot
    And the administrator sets online voting to OPEN
    And every voter casts their preference
    And the administrator closes voting and completes the tally
    Then the recorded tally configuration has    weighted_voting_policy=disabled-weighted-voting
    And the stored contest totals read Alice 4, Bob 3, Carol 2
    And the stored results of North alone read Alice 3, Bob 1, Carol 0

A single-contest tally decodes each contest's own ballot and stores the hand count
    [Tags]    layer:tally-behaviour
    [Documentation]    The session records single-contest and the tally decodes per-contest ballots
    ...    (packages/velvet/src/pipes/generate_reports/generate_reports.rs:648-656,1146-1154).
    ...    Hand count: contest Alice 4, Bob 3, Carol 2.
    Given a mayoral election held under the contest encryption policy single-contest
    Then the recorded tally configuration has    contest_encryption_policy=single-contest
    And the stored contest totals read Alice 4, Bob 3, Carol 2
    And the stored results of North alone read Alice 3, Bob 1, Carol 0

A multiple-contests tally decodes the voters' multi-contest ballots and stores the same hand count
    [Tags]    layer:tally-behaviour
    [Documentation]    Voters cast one ballot for all contests, decoded as such under the session's
    ...    multiple-contests policy; the hand count is unchanged: contest Alice 4, Bob 3, Carol 2.
    Given a mayoral election held under the contest encryption policy multiple-contests
    Then the recorded tally configuration has    contest_encryption_policy=multiple-contests
    And the stored contest totals read Alice 4, Bob 3, Carol 2
    And the stored results of North alone read Alice 3, Bob 1, Carol 0

An election whose tally is allowed is tallied
    [Tags]    layer:tally-behaviour    scope:election.status
    [Documentation]    allow_tally is kept on import (packages/windmill/src/services/import/
    ...    import_election_event.rs:1861-1878) and allowed lets the electoral results tally start
    ...    (packages/windmill/src/services/ceremonies/tally_validation.rs:50-51). Hand count: North
    ...    Alice 3, Bob 1; South Alice 1, Bob 2, Carol 2.
    Given a synthetic mayoral election counted by plurality-at-large
    And the areas North and South stand side by side
    And the election setting "status.allow_tally" is allowed
    And the voters of North prefer    @{NORTH VOTERS}
    And the voters of South prefer    @{SOUTH VOTERS}
    When the administrator imports the election event
    And the effective configuration is recorded in the log
    And the trustees complete the automatic key ceremony
    And the administrator publishes the ballot
    And the administrator sets online voting to OPEN
    And every voter casts their preference
    And the administrator closes voting and completes the tally
    Then the stored contest totals read Alice 4, Bob 3, Carol 2
    And the stored winner is Alice

An election whose tally is disallowed refuses the tally
    [Tags]    expected-refusal    layer:expected-refusal    scope:election.status
    [Documentation]    packages/windmill/src/services/ceremonies/tally_validation.rs:52-54.
    Given a mayoral election with the election setting "status.allow_tally" set to disallowed
    When the administrator tries to start the tally
    Then the tally should be refused mentioning "tallying is disabled by its configuration"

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

Delegating a vote to Alice’s first supporter adds one vote for Alice
    [Tags]    layer:tally-behaviour
    Given a synthetic mayoral election counted by plurality-at-large
    And the areas North and South stand side by side
    And the event setting "presentation.delegated_voting_policy" is enabled
    And the voters of North prefer    @{NORTH VOTERS}
    And the voters of South prefer    @{SOUTH VOTERS}
    And one additional voter in North delegates to voter 1 and does not vote
    When the administrator imports the election event
    And the administrator prepares the election and opens online voting
    And every voter casts their preference
    And the administrator closes voting and completes the tally
    Then the recorded tally configuration has    delegated_voting_policy=enabled
    And the stored results of North alone read Alice 4, Bob 1, Carol 0
    And the stored results of South alone read Alice 1, Bob 2, Carol 2
    And the stored contest totals read Alice 5, Bob 3, Carol 2
    And the stored winner is Alice

With delegation disabled the absent voter adds no vote for Alice
    [Tags]    layer:tally-behaviour
    Given a synthetic mayoral election counted by plurality-at-large
    And the areas North and South stand side by side
    And the event setting "presentation.delegated_voting_policy" is disabled
    And the voters of North prefer    @{NORTH VOTERS}
    And the voters of South prefer    @{SOUTH VOTERS}
    And one additional voter in North delegates to voter 1 and does not vote
    When the administrator imports the election event
    And the administrator prepares the election and opens online voting
    And every voter casts their preference
    And the administrator closes voting and completes the tally
    Then the recorded tally configuration has    delegated_voting_policy=disabled
    And the stored results of North alone read Alice 3, Bob 1, Carol 0
    And the stored results of South alone read Alice 1, Bob 2, Carol 2
    And the stored contest totals read Alice 4, Bob 3, Carol 2
    And the stored winner is Alice

With decoded ballots included an area weight still triples North’s votes
    [Tags]    layer:tally-behaviour
    [Documentation]    Voter weights cannot be published with decoded ballots. Area weights can.
    Given a synthetic mayoral election counted by plurality-at-large
    And the areas North and South stand side by side
    And North carries the area weight 3
    And the event setting "presentation.decoded_ballot_inclusion_policy" is included
    And the voters of North prefer    @{NORTH VOTERS}
    And the voters of South prefer    @{SOUTH VOTERS}
    When the administrator imports the election event
    And the administrator prepares the election and opens online voting
    And every voter casts their preference
    And the administrator closes voting and completes the tally
    Then the recorded tally configuration has    weighted_voting_policy=areas-weighted-voting
    ...    decoded_ballots_inclusion_policy=included
    And the stored results of North alone read Alice 9, Bob 3, Carol 0
    And the stored contest totals read Alice 10, Bob 5, Carol 2
    And the stored winner is Alice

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

A mayoral election with the election setting "${path}" set to ${value}
    A synthetic mayoral election counted by plurality-at-large
    The areas North and South stand side by side
    The election setting "${path}" is ${value}
    The administrator imports the election event
    The administrator prepares the election and opens online voting

A mayoral election held under the contest encryption policy ${policy}
    A synthetic mayoral election counted by plurality-at-large
    The areas North and South stand side by side
    The event setting "presentation.contest_encryption_policy" is ${policy}
    The voters of North prefer    @{NORTH VOTERS}
    The voters of South prefer    @{SOUTH VOTERS}
    The administrator imports the election event
    The effective configuration is recorded in the log
    The trustees complete the automatic key ceremony
    The administrator publishes the ballot
    The administrator sets online voting to OPEN
    Every voter casts their preference
    The administrator closes voting and completes the tally
