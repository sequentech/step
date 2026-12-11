# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    How many marks a contest accepts, how rankings, points and write-ins
...              are recorded, and what the voter sees when they are wrong.
...
...              The ballot style is built and the marks are encoded, decoded and checked by
...              release sequent-core, as the voting portal and the tally decode them.
Resource         election.resource
Test Tags        lane-core

*** Test Cases ***
The release ballot rules count an empty contest below a minimum of one as invalid without stopping the voter
    [Tags]    scope:contest    field:min_votes    value:below    layer:core-library
    Given A council contest with permissive policies where voters choose between 1 and 2 candidates
    When the voter marks nothing
    Then the contest errors should be errors.implicit.selectedMin
    And the contest should count as invalid
    And the ballot rules should not stop the voter before continuing

One mark meets a minimum of one
    [Tags]    scope:contest    field:min_votes    value:at    layer:core-library
    Given A council contest with permissive policies where voters choose between 1 and 2 candidates
    When the voter marks Alice
    Then the contest errors should be none
    And the contest should count as valid

Two marks are above a minimum of one and valid
    [Tags]    scope:contest    field:min_votes    value:above    layer:core-library
    Given A council contest with permissive policies where voters choose between 1 and 2 candidates
    When the voter marks Alice and Bob
    Then the contest errors should be none
    And the contest should count as valid

With a minimum of zero an empty contest is a blank vote
    [Tags]    scope:contest    field:min_votes    value:0    layer:core-library
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    When the voter marks nothing
    Then the contest errors should be none
    And the contest should count as blank

The release ballot rules stop the voter with an encoding error for a negative minimum
    [Tags]    scope:contest    field:min_votes    value:negative    layer:core-library
    Given A council contest with permissive policies where voters choose between -1 and 2 candidates
    When the voter marks Alice
    Then the contest errors should be errors.encoding.invalidMinVotes
    And the ballot rules should stop the voter before continuing
    And the contest should count as invalid

One mark is below a maximum of two and valid
    [Tags]    scope:contest    field:max_votes    value:below    layer:core-library
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    When the voter marks Carol
    Then the contest errors should be none
    And the contest should count as valid

Two marks reach a maximum of two and are valid
    [Tags]    scope:contest    field:max_votes    value:at    layer:core-library
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    When the voter marks Bob and Carol
    Then the contest errors should be none
    And the contest should count as valid

Three marks exceed a maximum of two and make the contest invalid
    [Tags]    scope:contest    field:max_votes    value:above    layer:core-library
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    When the voter marks Alice, Bob and Carol
    Then the contest errors should be errors.implicit.selectedMax
    And the contest should count as invalid

With a maximum of zero any mark is an over-vote
    [Tags]    scope:contest    field:max_votes    value:0    layer:core-library
    Given A council contest with permissive policies where voters choose between 0 and 0 candidates
    When the voter marks Alice
    Then the contest errors should be errors.implicit.selectedMax
    And the contest should count as invalid

The release ballot rules stop the voter with an encoding error for a negative maximum
    [Tags]    scope:contest    field:max_votes    value:negative    layer:core-library
    Given A council contest with permissive policies where voters choose between 0 and -1 candidates
    When the voter marks Alice
    Then the contest errors should be errors.encoding.invalidMaxVotes
    And the ballot rules should stop the voter before continuing

The release ballot codec records every plurality-at-large mark as a first choice
    [Tags]    scope:contest    field:counting_algorithm    value:plurality-at-large    layer:core-library
    Given A council contest with permissive policies where voters choose between 0 and 3 candidates
    And the contest setting counting_algorithm is plurality-at-large
    When the voter gives these positions    Alice=1    Bob=2
    Then the decoded marks should be    Alice=1    Bob=1
    And the contest should count as valid
    And the ballot should be encrypted

The release ballot codec keeps the order of an instant-runoff ranking
    [Tags]    scope:contest    field:counting_algorithm    value:instant-runoff    layer:core-library
    Given A ranked contest with permissive policies where voters rank up to 3 candidates
    When the voter gives these positions    Alice=1    Bob=2
    Then the decoded marks should be    Alice=1    Bob=2
    And the contest should count as valid
    And the ballot should be encrypted

The release ballot rules open the warning dialog for a duplicated rank under duplicated rank policy allowed-warn-and-dialog
    [Tags]    scope:contest.presentation    field:duplicated_rank_policy    layer:core-library
    [Template]    Two candidates ranked first under duplicated rank policy
    allowed-warn-and-dialog    not stop    warn

The release ballot rules stop the voter on a duplicated rank under duplicated rank policy not-allowed-warn-and-dialog
    [Tags]    scope:contest.presentation    field:duplicated_rank_policy    layer:core-library
    [Template]    Two candidates ranked first under duplicated rank policy
    not-allowed-warn-and-dialog    stop    not warn

The release ballot rules open the warning dialog for a gap in the ranking under preference gaps policy allowed-warn-and-dialog
    [Tags]    scope:contest.presentation    field:preference_gaps_policy    layer:core-library
    [Template]    A first and a third preference under preference gaps policy
    allowed-warn-and-dialog    not stop    warn

The release ballot rules stop the voter on a gap in the ranking under preference gaps policy not-allowed-warn-and-dialog
    [Tags]    scope:contest.presentation    field:preference_gaps_policy    layer:core-library
    [Template]    A first and a third preference under preference gaps policy
    not-allowed-warn-and-dialog    stop    not warn

Two councillors exceed a limit of one selection per candidate type
    [Tags]    scope:contest.presentation    field:max_selections_per_type    value:1    layer:core-library
    [Template]    Alice and Bob of the same type with a per-type limit
    1    errors.implicit.maxSelectionsPerType    invalid

Two councillors fit a limit of two selections per candidate type
    [Tags]    scope:contest.presentation    field:max_selections_per_type    value:2    layer:core-library
    [Template]    Alice and Bob of the same type with a per-type limit
    2    none    valid

Without a per-type limit two councillors are valid
    [Tags]    scope:contest.presentation    field:max_selections_per_type    value:absent    layer:core-library
    [Template]    Alice and Bob of the same type with a per-type limit
    <absent>    none    valid

A base32 write-in is recorded in capital letters
    [Tags]    scope:contest.presentation    field:base32_writeins    value:true    layer:core-library
    Given a contest with a write-in line and write-ins allowed
    And the contest setting presentation.base32_writeins is true
    When the voter writes in Jane Doe on Write-in
    Then the decoded write-in on Write-in should be JANE DOE

A base32 write-in cannot hold a letter outside its alphabet
    [Tags]    scope:contest.presentation    field:base32_writeins    value:true    layer:core-library
    Given a contest with a write-in line and write-ins allowed
    And the contest setting presentation.base32_writeins is true
    When the voter writes in Zoë on Write-in
    Then the selection should not be encodable because cannot be mapped to byte

A UTF-8 write-in keeps its letters and case
    [Tags]    scope:contest.presentation    field:base32_writeins    value:false    layer:core-library
    Given a contest with a write-in line and write-ins allowed
    And the contest setting presentation.base32_writeins is false
    When the voter writes in Zoë on Write-in
    Then the decoded write-in on Write-in should be Zoë

With write-ins not allowed the written name is not recorded
    [Tags]    scope:contest.presentation    field:allow_writeins    value:false    layer:core-library
    Given a contest with a write-in line and write-ins allowed
    And the contest setting presentation.allow_writeins is false
    When the voter writes in Jane on Write-in
    Then the decoded write-in on Write-in should be nothing

With write-ins allowed the written name is recorded
    [Tags]    scope:contest.presentation    field:allow_writeins    value:true    layer:core-library
    Given a contest with a write-in line and write-ins allowed
    When the voter writes in Jane on Write-in
    Then the decoded write-in on Write-in should be JANE

A cumulative contest with three checkboxes records three points for one candidate
    [Tags]    scope:contest.presentation    field:cumulative_number_of_checkboxes    value:3    layer:core-library
    Given a cumulative contest with 3 checkboxes per candidate
    When the voter gives these points    Alice=3
    Then the decoded marks should be    Alice=3
    And the ballot should be encrypted

A cumulative contest with two checkboxes records two points and one point
    [Tags]    scope:contest.presentation    field:cumulative_number_of_checkboxes    value:2    layer:core-library
    Given a cumulative contest with 2 checkboxes per candidate
    When the voter gives these points    Alice=2    Bob=1
    Then the decoded marks should be    Alice=2    Bob=1
    And the contest should count as valid
    And the ballot should be encrypted

*** Keywords ***
Two candidates ranked first under duplicated rank policy
    [Arguments]    ${policy}    ${stopped}    ${warned}
    Given A ranked contest with permissive policies where voters rank up to 3 candidates
    And the contest setting presentation.duplicated_rank_policy is ${policy}
    When the voter gives these positions    Alice=1    Bob=1
    Then the contest errors should be errors.implicit.duplicatedPosition
    And the ballot rules should ${stopped} the voter before continuing
    And the ballot rules should ${warned} the voter before continuing

A first and a third preference under preference gaps policy
    [Arguments]    ${policy}    ${stopped}    ${warned}
    Given A ranked contest with permissive policies where voters rank up to 3 candidates
    And the contest setting presentation.preference_gaps_policy is ${policy}
    When the voter gives these positions    Alice=1    Bob=3
    Then the contest errors should be errors.implicit.preferenceOrderWithGaps
    And the ballot rules should ${stopped} the voter before continuing
    And the ballot rules should ${warned} the voter before continuing

Alice and Bob of the same type with a per-type limit
    [Arguments]    ${limit}    ${errors}    ${state}
    Given A council contest with permissive policies where voters choose between 0 and 3 candidates
    And candidate Alice setting type is councillor
    And candidate Bob setting type is councillor
    And the contest setting presentation.max_selections_per_type is ${limit}
    When the voter marks Alice and Bob
    Then the contest errors should be ${errors}
    And the contest should count as ${state}

A contest with a write-in line and write-ins allowed
    A council contest with permissive policies where voters choose between 0 and 1 candidates
    the contest also offers a write-in option Write-in
    the contest setting presentation.allow_writeins is true

A cumulative contest with ${checkboxes} checkboxes per candidate
    A council contest with permissive policies where voters choose between 0 and 3 candidates
    the contest setting counting_algorithm is cumulative
    the contest setting presentation.candidates_selection_policy is cumulative
    the contest setting presentation.cumulative_number_of_checkboxes is ${checkboxes}
