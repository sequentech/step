# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Election and contest values the OVCS import check refuses before any import
...              task starts.
...
...              harvest reads the uploaded file and runs the shared sequent-core validation
...              (windmill services/import/import_election_event.rs:1608 check_bundle, calling
...              sequent-core election_config/validate.rs:153 validate) before it queues the
...              import. A refused file is answered with "Error checking import: The election
...              event bundle cannot be imported" and one "error: <path>: <reason>" line per
...              problem (harvest routes/insert_election_event.rs:182-197, sequent-core
...              election_config/problem.rs:303-317), which step-cli prints. Paths name the
...              file as authored, before import gives every record a new id. Every case
...              changes one value of the fixture that imports in the other suites.
...
...              OVCS only (product:ovcs): release 10.1 has no sequent-core election_config, so
...              harvest checks only the zip and JSON shape and these values fail inside the
...              import task instead.
Library          ../common/BatteryElection.py
Library          ElectionStack.py
Test Teardown    Remove the local fixture and CLI session
Test Timeout     5 minutes
Test Tags        lane-stack    product:ovcs

*** Test Cases ***
The import check refuses a grace period policy it does not know
    [Tags]    scope:election.presentation    field:grace_period_policy    layer:expected-refusal
    [Template]    The import check refuses the election setting
    presentation.grace_period_policy    "grace-period-with-alert"
    ...    elections[0].presentation.grace_period_policy: 'grace-period-with-alert' is not a valid grace_period_policy

The import check refuses a negative grace period
    [Tags]    scope:election.presentation    field:grace_period_secs    value:negative    layer:expected-refusal
    [Template]    The import check refuses the election setting
    presentation.grace_period_secs    -1
    ...    elections[0].presentation.grace_period_secs: -1 is not a length of time

The import check refuses a contest order it does not know
    [Tags]    scope:election.presentation    field:contests_order    layer:expected-refusal
    [Template]    The import check refuses the election setting
    presentation.contests_order    "by-size"
    ...    elections[0].presentation.contests_order: 'by-size' is not a valid contests_order

The import check refuses a start screen title policy it does not know
    [Tags]    scope:election.presentation    field:start_screen_title_policy    layer:expected-refusal
    [Template]    The import check refuses the election setting
    presentation.start_screen_title_policy    "banner"
    ...    elections[0].presentation.start_screen_title_policy: 'banner' is not a valid start_screen_title_policy

The import check refuses a negative number of allowed votes
    [Tags]    scope:election    field:num_allowed_revotes    value:negative    layer:expected-refusal
    [Template]    The import check refuses the election setting
    num_allowed_revotes    -1
    ...    elections[0].num_allowed_revotes: -1 is not a number of votes

The import check refuses an under-vote policy it does not know
    [Tags]    scope:contest.presentation    field:under_vote_policy    layer:expected-refusal
    [Template]    The import check refuses the contest setting
    presentation.under_vote_policy    "warn-loudly"
    ...    contests[0].presentation.under_vote_policy: 'warn-loudly' is not a valid under_vote_policy

The import check refuses a blank vote policy it does not know
    [Tags]    scope:contest.presentation    field:blank_vote_policy    layer:expected-refusal
    [Template]    The import check refuses the contest setting
    presentation.blank_vote_policy    "maybe"
    ...    contests[0].presentation.blank_vote_policy: 'maybe' is not a valid blank_vote_policy

The import check refuses an invalid vote policy it does not know
    [Tags]    scope:contest.presentation    field:invalid_vote_policy    layer:expected-refusal
    [Template]    The import check refuses the contest setting
    presentation.invalid_vote_policy    "maybe"
    ...    contests[0].presentation.invalid_vote_policy: 'maybe' is not a valid invalid_vote_policy

The import check refuses a duplicated rank policy it does not know
    [Tags]    scope:contest.presentation    field:duplicated_rank_policy    layer:expected-refusal
    [Template]    The import check refuses the contest setting
    presentation.duplicated_rank_policy    "ignore"
    ...    contests[0].presentation.duplicated_rank_policy: 'ignore' is not a valid duplicated_rank_policy

The import check refuses a preference gaps policy it does not know
    [Tags]    scope:contest.presentation    field:preference_gaps_policy    layer:expected-refusal
    [Template]    The import check refuses the contest setting
    presentation.preference_gaps_policy    "ignore"
    ...    contests[0].presentation.preference_gaps_policy: 'ignore' is not a valid preference_gaps_policy

The import check refuses a candidate order it does not know
    [Tags]    scope:contest.presentation    field:candidates_order    layer:expected-refusal
    [Template]    The import check refuses the contest setting
    presentation.candidates_order    "by-age"
    ...    contests[0].presentation.candidates_order: 'by-age' is not a valid candidates_order

The import check refuses a collapsible lists value the platform does not list
    [Documentation]    The ballot style builder keeps any text here (contest_publication.robot);
    ...    the import check is what refuses it on OVCS.
    [Tags]    scope:contest.presentation    field:collapsible_lists    value:unknown    layer:expected-refusal
    [Template]    The import check refuses the contest setting
    presentation.collapsible_lists    "sideways"
    ...    contests[0].presentation.collapsible_lists: 'sideways' is not a valid collapsible_lists

The import check refuses a checkable lists value the platform does not list
    [Tags]    scope:contest.presentation    field:enable_checkable_lists    value:unknown    layer:expected-refusal
    [Template]    The import check refuses the contest setting
    presentation.enable_checkable_lists    "everything"
    ...    contests[0].presentation.enable_checkable_lists: 'everything' is not a valid enable_checkable_lists

The import check refuses zero columns
    [Tags]    scope:contest.presentation    field:columns    value:0    layer:expected-refusal
    [Template]    The import check refuses the contest setting
    presentation.columns    0
    ...    contests[0].presentation.columns: 0 columns is not a layout

The import check refuses a negative per-type selection limit
    [Tags]    scope:contest.presentation    field:max_selections_per_type    value:negative    layer:expected-refusal
    [Template]    The import check refuses the contest setting
    presentation.max_selections_per_type    -1
    ...    contests[0].presentation.max_selections_per_type: -1 is not a number of selections

The import check refuses a tie breaking policy it does not know
    [Documentation]    The ballot style builder publishes an unknown value as null
    ...    (contest_publication.robot); the import check refuses it on OVCS.
    [Tags]    scope:contest.tally_configuration    field:tie_breaking_policy    value:unknown    layer:expected-refusal
    [Template]    The import check refuses the contest setting
    tally_configuration    {"tie_breaking_policy": "coin-toss"}
    ...    contests[0].tally_configuration.tie_breaking_policy: 'coin-toss' is not a tie-breaking policy

The import check refuses a counting method it does not know
    [Tags]    scope:contest    field:counting_algorithm    layer:expected-refusal
    [Template]    The import check refuses the contest setting
    counting_algorithm    "bogus"
    ...    contests[0].counting_algorithm: 'bogus' is not a counting algorithm

The import check refuses a contest without a counting method
    [Tags]    scope:contest    field:counting_algorithm    value:absent    layer:expected-refusal
    Given a synthetic election event with 1 eligible voters
    And the fixture leaves out the contest setting "counting_algorithm"
    Then the import check should refuse the file because    contests[0].counting_algorithm: nothing is not a counting algorithm

The import check refuses a voting type it does not know
    [Tags]    scope:contest    field:voting_type    layer:expected-refusal
    [Template]    The import check refuses the contest setting
    voting_type    "approval"
    ...    contests[0].voting_type: 'approval' is not a voting type

The import check refuses a preferential contest counted by plurality
    [Tags]    scope:contest    field:voting_type    value:preferential    layer:expected-refusal
    [Template]    The import check refuses the contest setting
    voting_type    "preferential"
    ...    contests[0].counting_algorithm: a preferential contest counted by 'plurality-at-large', which ignores rankings

The import check refuses a non-preferential contest counted by instant-runoff
    [Tags]    scope:contest    field:voting_type    value:non-preferential    layer:expected-refusal
    [Template]    The import check refuses the contest setting
    counting_algorithm    "instant-runoff"
    ...    contests[0].counting_algorithm: a non-preferential contest counted by 'instant-runoff', which needs ranked ballots

The import check refuses a negative minimum
    [Tags]    scope:contest    field:min_votes    value:negative    layer:expected-refusal
    [Template]    The import check refuses the contest setting
    min_votes    -1
    ...    contests[0].min_votes: min_votes is -1, and a count cannot be negative

The import check refuses a negative maximum
    [Tags]    scope:contest    field:max_votes    value:negative    layer:expected-refusal
    [Template]    The import check refuses the contest setting
    max_votes    -1
    ...    contests[0].max_votes: max_votes is -1, and a count cannot be negative

The import check refuses a minimum above the maximum
    [Tags]    scope:contest    field:min_votes    value:above-maximum    layer:expected-refusal
    Given a synthetic election event with 1 eligible voters
    And apply fixture settings    contest.min_votes=2    contest.max_votes=1
    Then the import check should refuse the file because    contests[0].min_votes: min_votes 2 is above max_votes 1

The import check refuses a maximum above the number of candidates
    [Tags]    scope:contest    field:max_votes    value:above-candidates    layer:expected-refusal
    [Template]    The import check refuses the contest setting
    max_votes    4
    ...    contests[0].max_votes: allows 4 selections among 3 candidates

The import check refuses more winners than candidates
    [Tags]    scope:contest    field:winning_candidates_num    value:above-candidates    layer:expected-refusal
    [Template]    The import check refuses the contest setting
    winning_candidates_num    4
    ...    contests[0].winning_candidates_num: elects 4 of 3 candidates

The import check refuses a negative number of winners
    [Tags]    scope:contest    field:winning_candidates_num    value:negative    layer:expected-refusal
    [Template]    The import check refuses the contest setting
    winning_candidates_num    -1
    ...    contests[0].winning_candidates_num: winning_candidates_num is -1, and a count cannot be negative

The import check warns about a spoil ballot option without a second vote
    [Documentation]    A warning alone does not refuse a file and step-cli prints only errors, so
    ...    the file also carries an unknown counting method; the refused check keeps its
    ...    whole report, warnings included, in the failed task.
    [Tags]    scope:election    field:spoil_ballot_option    value:true    layer:service-behaviour
    [Template]    A refused import check with spoil ballot option and allowed votes
    true    1    warns

The import check does not warn about a spoil ballot option when a second vote is allowed
    [Tags]    scope:election    field:spoil_ballot_option    value:true    layer:service-behaviour
    [Template]    A refused import check with spoil ballot option and allowed votes
    true    2    does not warn

The import check does not warn without a spoil ballot option
    [Tags]    scope:election    field:spoil_ballot_option    value:false    layer:service-behaviour
    [Template]    A refused import check with spoil ballot option and allowed votes
    false    1    does not warn

*** Keywords ***
A refused import check with spoil ballot option and allowed votes
    [Arguments]    ${spoil}    ${votes}    ${expectation}
    Given a synthetic election event with 1 eligible voters
    And the election setting "spoil_ballot_option" is ${spoil}
    And the election setting "num_allowed_revotes" is ${votes}
    And the contest setting "counting_algorithm" is "bogus"
    Then the import check should refuse the file because    contests[0].counting_algorithm: 'bogus' is not a counting algorithm
    IF    "${expectation}" == "warns"
        And the refused import should warn "election.spoil-without-revote" at elections[0].spoil_ballot_option
    ELSE
        And the refused import should not warn "election.spoil-without-revote"
    END

The import check refuses the election setting
    [Arguments]    ${path}    ${value}    ${reason}
    Given a synthetic election event with 1 eligible voters
    And the election setting "${path}" is ${value}
    Then the import check should refuse the file because    ${reason}

The import check refuses the contest setting
    [Arguments]    ${path}    ${value}    ${reason}
    Given a synthetic election event with 1 eligible voters
    And the contest setting "${path}" is ${value}
    Then the import check should refuse the file because    ${reason}

The import check should refuse the file because
    [Arguments]    ${reason}
    Importing the election event should be refused
    The import refusal should report "Error checking import: The election event bundle cannot be imported"
    The import refusal should report "error: ${reason}"
    No election from this case's import file should be stored
