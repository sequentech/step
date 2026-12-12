# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Paper counts imported from a canonical CSV, as the import preview resolves and checks them.
...
...              `step-cli step tally-sheet import-preview` uploads the CSV and returns the preview of the
...              ballot boxes it would create. Each CSV row names its area by the area's name and its
...              contest and candidates by external id
...              (packages/windmill/src/services/tally_sheet_import/application.rs:734-830). A count's
...              candidate marks must lie between one and the contest's most marks per unblank valid
...              ballot: max_votes, times cumulative_number_of_checkboxes for a cumulative contest only
...              (packages/windmill/src/services/tally_sheet_import/validation.rs:25-36;
...              packages/sequent-core/src/services/tally_sheet_validation.rs:131-149,207-233).
...              Hand count for each case: two unblank valid ballots and max_votes 1.
Library          TallyStack.py
Test Teardown    Archive the election event and remove the local fixture
Test Timeout     15 minutes
Test Tags        lane-stack    scope:tally_sheet

*** Test Cases ***
A paper count import resolves the area it names to that area's ballot box
    [Tags]    scope:area    layer:service-behaviour
    Given an imported plurality-at-large election
    When a clerk previews a PAPER paper count import for North of 2 ballots marking    Alice=1    Bob=1    Carol=0
    Then the import preview accepts the count for North
    When a clerk submits that PAPER count as a new import
    And a supervisor approves the imported count
    Then the approved sheet for North should belong to that import

A paper count import naming no area of the event is refused
    [Tags]    scope:area    expected-refusal    layer:expected-refusal
    Given an imported plurality-at-large election
    When a clerk previews a PAPER paper count import for Nowhere of 2 ballots marking    Alice=1    Bob=1    Carol=0
    Then the import preview refuses the count with unresolved_ballot_box mentioning "Area 'Nowhere' not found"

A cumulative contest with three checkboxes per candidate accepts three marks on each of two ballots
    [Tags]    scope:contest.presentation    layer:service-behaviour
    Given an imported cumulative election with 3 checkboxes per candidate
    When a clerk previews a PAPER paper count import for North of 2 ballots marking    Alice=4    Bob=2    Carol=0
    Then the import preview accepts the count for North

A cumulative contest with two checkboxes per candidate refuses three marks on each of two ballots
    [Tags]    scope:contest.presentation    expected-refusal    layer:expected-refusal
    Given an imported cumulative election with 2 checkboxes per candidate
    When a clerk previews a PAPER paper count import for North of 2 ballots marking    Alice=4    Bob=2    Carol=0
    Then the import preview refuses the count with invalid_total_valid_votes mentioning "candidate votes (6) must be between 2 and 4"

A plurality contest ignores the checkbox count and refuses more than one mark per ballot
    [Tags]    scope:contest.presentation    expected-refusal    layer:expected-refusal
    Given an imported plurality-at-large election with 3 checkboxes per candidate
    When a clerk previews a PAPER paper count import for North of 2 ballots marking    Alice=4    Bob=2    Carol=0
    Then the import preview refuses the count with invalid_total_valid_votes mentioning "candidate votes (6) must be between 2 and 2"

*** Keywords ***
An imported ${algorithm} election with ${checkboxes} checkboxes per candidate
    A synthetic mayoral election counted by ${algorithm}
    The contest setting "presentation.cumulative_number_of_checkboxes" is ${checkboxes}
    Import it with North and South side by side

An imported ${algorithm} election
    A synthetic mayoral election counted by ${algorithm}
    Import it with North and South side by side

Import it with North and South side by side
    The areas North and South stand side by side
    The contest and its candidates carry external ids for paper count imports
    The administrator imports the election event
