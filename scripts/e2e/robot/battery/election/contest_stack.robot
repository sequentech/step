# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Contest settings on the stack: what import stores and refuses, and
...              how the number of winners and the mark limits decide the tally of real cast
...              ballots. Totals are written by hand from the ballots each case casts.
...              Read-back cases read the named configurations of stack-events.json, each
...              imported once per run.
Library          ../common/BatteryElection.py
Library          ElectionStack.py
Test Teardown    Remove the local fixture and CLI session
Test Timeout     10 minutes
Test Tags        lane-stack

*** Test Cases ***
Import stores the contest's labels, conditions and image reference
    [Tags]    scope:contest    field:labels    field:conditions    field:image_document_id    layer:import-persistence-publication-contract
    Given the configured election event contest-north is imported
    Then the stored contest setting "labels" should be {"ward": "north"}
    And the stored contest setting "conditions" should be {"requires": "registered-voter"}
    And the stored contest setting "image_document_id" should be "council-seat-banner"

Import stores an inactive contest
    [Tags]    scope:contest    field:is_active    value:false    layer:import-persistence-publication-contract
    Given the configured election event contest-north is imported
    Then the stored contest setting "is_active" should be false

Import stores an active contest
    [Tags]    scope:contest    field:is_active    value:true    layer:import-persistence-publication-contract
    Given the configured election event contest-south is imported
    Then the stored contest setting "is_active" should be true

Import stores the contest tally configuration, voting type, encryption flag and annotations
    [Tags]    scope:contest    field:tally_configuration    field:voting_type    field:is_encrypted    field:annotations    layer:import-persistence-publication-contract
    Given the configured election event contest-north is imported
    Then the stored contest setting "tally_configuration" should be {"tie_breaking_policy": "external-procedure"}
    And the stored contest setting "voting_type" should be "preferential"
    And the stored contest setting "is_encrypted" should be true
    And the stored contest setting "annotations" should be {"ivr:i18n": "{\\"en\\":{}}"}

The published ballot carries the contest's tie breaking policy
    [Tags]    scope:contest.tally_configuration    field:tie_breaking_policy    layer:import-persistence-publication-contract
    Given the configured election event contest-south is imported
    When the trustees complete the automatic key ceremony
    And the administrator publishes the ballot
    Then the published ballot style setting "contests.0.tie_breaking_policy" should be "external-procedure"

Import refuses an unknown contest presentation policy before the import task starts
    [Documentation]    OVCS: harvest's import check (sequent-core election_config/validate.rs)
    ...    refuses the bundle before any import task, naming the path and the value.
    [Tags]    product:ovcs    scope:contest.presentation    field:over_vote_policy    layer:expected-refusal
    Given a synthetic election event with 1 eligible voters
    And the contest setting "presentation.over_vote_policy" is "bogus"
    Then importing the election event should be refused
    And the import refusal should report "Error checking import: The election event bundle cannot be imported"
    And the import refusal should report "error: contests[0].presentation.over_vote_policy: 'bogus' is not a valid over_vote_policy"
    And no election from this case's import file should be stored

Import refuses an unknown contest presentation policy
    [Documentation]    Release 10.1 has no import check for presentation values: the import task
    ...    starts and fails inserting the contest, and the task log names only that step
    ...    (windmill services/import/import_election_event.rs:2087).
    [Tags]    product:release-10.1    scope:contest.presentation    field:over_vote_policy    layer:expected-refusal
    Given a synthetic election event with 1 eligible voters
    And the contest setting "presentation.over_vote_policy" is "bogus"
    Then importing the election event should be refused
    And the import refusal should report "Failed to create election event: Import election event task failed"
    And the failed import task should name the step "Error inserting contest"
    And no election from this case's import file should be stored

Import refuses an unknown candidate layout in the import task
    [Documentation]    The import check does not list candidates_layout, so the file reaches the
    ...    import task, whose contest insert reads the typed contest presentation.
    [Tags]    product:ovcs    scope:contest.presentation    field:candidates_layout    layer:expected-refusal
    Given a synthetic election event with 1 eligible voters
    And the contest setting "presentation.candidates_layout" is "grid"
    Then importing the election event should be refused
    And the import refusal should report "Failed to create election event: Import election event task failed"
    And the failed import task should name the step "Error inserting contest"
    And the import refusal should report "unknown variant `grid`"
    And no election from this case's import file should be stored

Import accepts a known contest presentation policy
    [Tags]    scope:contest.presentation    field:over_vote_policy    value:allowed    layer:import-persistence-publication-contract
    Given a synthetic election event with 1 eligible voters
    And the contest setting "presentation.over_vote_policy" is "allowed"
    When the administrator imports the election event
    Then the stored contest setting "presentation.over_vote_policy" should be "allowed"

A three-way instant-runoff tie is decided by lot under random tie breaking
    [Tags]    scope:contest.tally_configuration    field:tie_breaking_policy    value:random    layer:tally-behaviour    field:voting_type
    Given a three-way first-preference tie in an instant-runoff contest with tie breaking random
    When the administrator closes voting and completes the tally
    Then exactly one of Alice, Bob and Carol should be elected

A three-way instant-runoff tie waits for the administrator under external-procedure tie breaking
    [Tags]    scope:contest.tally_configuration    field:tie_breaking_policy    value:external-procedure    layer:tally-behaviour
    Given a three-way first-preference tie in an instant-runoff contest with tie breaking external-procedure
    When the administrator closes voting and starts the tally
    Then the tally should wait for an administrator tie-break between Alice, Bob and Carol

Two winning candidates are elected in order of their totals
    [Tags]    scope:contest    field:winning_candidates_num    value:2    layer:tally-behaviour
    [Template]    Four ballots in a two-mark contest elect
    2    Alice    Bob

One winning candidate is elected from the same ballots
    [Tags]    scope:contest    field:winning_candidates_num    value:1    layer:tally-behaviour
    [Template]    Four ballots in a two-mark contest elect
    1    Alice

An empty ballot below a minimum of one mark is tallied as invalid
    [Tags]    scope:contest    field:min_votes    value:below    layer:tally-behaviour
    Given a synthetic election event with 2 eligible voters
    And apply fixture settings    contest.min_votes=1    contest.max_votes=1    contest.presentation.blank_vote_policy=allowed
    And the administrator imports the election event
    And the administrator prepares the election and opens online voting
    When voter 1 casts a ballot for Alice
    And voter 2 tries to cast a ballot for ${EMPTY}
    Then the ballot should be accepted
    When the administrator closes voting and completes the tally
    Then there should be 1 valid ballots, 0 blank ballots and 1 invalid ballots
    And the candidate totals should be    Alice=1    Bob=0    Carol=0

An empty ballot with a minimum of zero marks is tallied as blank
    [Tags]    scope:contest    field:min_votes    value:0    layer:tally-behaviour
    Given a synthetic election event with 2 eligible voters
    And apply fixture settings    contest.min_votes=0    contest.max_votes=1    contest.presentation.blank_vote_policy=allowed
    And the administrator imports the election event
    And the administrator prepares the election and opens online voting
    When voter 1 casts a ballot for Alice
    And voter 2 tries to cast a ballot for ${EMPTY}
    Then the ballot should be accepted
    When the administrator closes voting and completes the tally
    Then there should be 2 valid ballots, 1 blank ballots and 0 invalid ballots
    And the candidate totals should be    Alice=1    Bob=0    Carol=0

Two marks above a maximum of one are tallied as invalid and not counted
    [Tags]    scope:contest    field:max_votes    value:above    layer:tally-behaviour
    Given a synthetic election event with 2 eligible voters
    And apply fixture settings    contest.min_votes=0    contest.max_votes=1    contest.presentation.over_vote_policy=allowed
    And the administrator imports the election event
    And the administrator prepares the election and opens online voting
    When voter 1 casts a ballot for Alice
    And voter 2 tries to cast a ballot for Alice,Bob
    Then the ballot should be accepted
    When the administrator closes voting and completes the tally
    Then there should be 1 valid ballots, 0 blank ballots and 1 invalid ballots
    And the candidate totals should be    Alice=1    Bob=0    Carol=0

An inactive contest is still voted on and counted
    [Documentation]    Ignored path: no service reads is_active, so an inactive contest is
    ...    published, voted and tallied like an active one.
    [Tags]    scope:contest    field:is_active    value:false    layer:tally-behaviour
    Given a synthetic election event with 1 eligible voters
    And the contest setting "is_active" is false
    And the administrator imports the election event
    And the administrator prepares the election and opens online voting
    And voter 1 casts a ballot for Alice
    When the administrator closes voting and completes the tally
    Then the candidate totals should be    Alice=1    Bob=0    Carol=0

*** Keywords ***
A three-way first-preference tie in an instant-runoff contest with tie breaking ${policy}
    Given a synthetic election event with 3 eligible voters
    And apply fixture settings    contest.counting_algorithm=instant-runoff    contest.voting_type=preferential    contest.min_votes=1    contest.max_votes=3
    And the contest setting "tally_configuration" is {"tie_breaking_policy": "${policy}"}
    And the administrator imports the election event
    And the administrator prepares the election and opens online voting
    And voter 1 casts a ballot for Alice
    And voter 2 casts a ballot for Bob
    And voter 3 casts a ballot for Carol

Four ballots in a two-mark contest elect
    [Arguments]    ${winners}    @{elected}
    Given a synthetic election event with 4 eligible voters
    And apply fixture settings    contest.min_votes=1    contest.max_votes=2    contest.winning_candidates_num=${winners}
    And the administrator imports the election event
    And the administrator prepares the election and opens online voting
    When voter 1 casts a ballot for Alice,Bob
    And voter 2 casts a ballot for Alice,Bob
    And voter 3 casts a ballot for Alice
    And voter 4 casts a ballot for Carol
    And the administrator closes voting and completes the tally
    Then there should be 4 valid ballots, 0 blank ballots and 0 invalid ballots
    And the candidate totals should be    Alice=3    Bob=2    Carol=1
    And the elected candidates in order should be    @{elected}
