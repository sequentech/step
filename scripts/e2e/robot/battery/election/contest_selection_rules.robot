# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    How a contest's selection policies treat a voter's marks.
...
...              Each case publishes the ballot with the release publication code, then
...              re-encodes the voter's marks and applies the voting screen rules exactly as
...              the voting portal does through sequent-core: "stopped" means the Next
...              button rule refuses to continue, "warned" means the confirmation dialog
...              rule fires. Errors make the contest count as invalid in the tally; alerts
...              are messages that do not invalidate it.
Resource         election.resource
Test Tags        lane-core

*** Test Cases ***
The release ballot rules record a third mark without a message under over-vote policy allowed
    [Tags]    scope:contest.presentation    field:over_vote_policy    layer:core-library
    [Template]    Three marks in a two-seat contest under over-vote policy
    allowed    not stop    not warn    none

The release ballot rules give a message but no dialog for a third mark under over-vote policy allowed-with-msg
    [Tags]    scope:contest.presentation    field:over_vote_policy    layer:core-library
    [Template]    Three marks in a two-seat contest under over-vote policy
    allowed-with-msg    not stop    not warn    errors.implicit.selectedMax

The release ballot rules open the warning dialog but let the voter continue after a third mark under over-vote policy allowed-with-msg-and-alert
    [Tags]    scope:contest.presentation    field:over_vote_policy    layer:core-library
    [Template]    Three marks in a two-seat contest under over-vote policy
    allowed-with-msg-and-alert    not stop    warn    errors.implicit.selectedMax

The release ballot rules stop the voter after a third mark under over-vote policy not-allowed-with-msg-and-alert
    [Tags]    scope:contest.presentation    field:over_vote_policy    layer:core-library
    [Template]    Three marks in a two-seat contest under over-vote policy
    not-allowed-with-msg-and-alert    stop    not warn    errors.implicit.selectedMax

The release ballot rules report a third mark without a dialog under over-vote policy not-allowed-with-msg-and-disable
    [Tags]    scope:contest.presentation    field:over_vote_policy    layer:core-library
    [Template]    Three marks in a two-seat contest under over-vote policy
    not-allowed-with-msg-and-disable    not stop    not warn    errors.implicit.selectedMax

The release ballot rules give the limit-reached message at exactly two marks under over-vote policy not-allowed-with-msg-and-disable
    [Tags]    scope:contest.presentation    field:over_vote_policy    layer:core-library
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest setting presentation.over_vote_policy is not-allowed-with-msg-and-disable
    When the voter marks Alice and Bob
    Then the contest alerts should be errors.implicit.overVoteDisabled
    And the contest errors should be none
    And the contest should count as valid

Without an over-vote policy the release ballot rules open the warning dialog for a third mark
    [Tags]    scope:contest.presentation    field:over_vote_policy    value:absent    layer:core-library
    [Template]    Three marks in a two-seat contest under over-vote policy
    <absent>    not stop    warn    errors.implicit.selectedMax

The release ballot rules give no undervote message for one of two seats under under-vote policy allowed
    [Tags]    scope:contest.presentation    field:under_vote_policy    layer:core-library
    [Template]    One mark in a two-seat contest under under-vote policy
    allowed    none    not warn

The release ballot rules give an undervote message without a dialog under under-vote policy warn
    [Tags]    scope:contest.presentation    field:under_vote_policy    layer:core-library
    [Template]    One mark in a two-seat contest under under-vote policy
    warn    errors.implicit.underVote    not warn

The release ballot rules give an undervote message without a dialog under under-vote policy warn-only-in-review
    [Tags]    scope:contest.presentation    field:under_vote_policy    layer:core-library
    [Template]    One mark in a two-seat contest under under-vote policy
    warn-only-in-review    errors.implicit.underVote    not warn

The release ballot rules open the warning dialog for one of two seats under under-vote policy warn-and-alert
    [Tags]    scope:contest.presentation    field:under_vote_policy    layer:core-library
    [Template]    One mark in a two-seat contest under under-vote policy
    warn-and-alert    errors.implicit.underVote    warn

The release ballot rules give an undervote message but no voting-screen dialog under under-vote policy warn-and-confirm-in-review
    [Tags]    scope:contest.presentation    field:under_vote_policy    layer:core-library
    [Template]    One mark in a two-seat contest under under-vote policy
    warn-and-confirm-in-review    errors.implicit.underVote    not warn

The release ballot rules give no undervote message once both seats are filled under under-vote policy warn-and-alert
    [Tags]    scope:contest.presentation    field:under_vote_policy    layer:core-library
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest setting presentation.under_vote_policy is warn-and-alert
    When the voter marks Alice and Bob
    Then the contest alerts should be none
    And the ballot rules should not warn the voter before continuing
    And the contest should count as valid

The release ballot rules count an empty contest as blank under blank vote policy allowed
    [Tags]    scope:contest.presentation    field:blank_vote_policy    layer:core-library
    [Template]    An empty contest under blank vote policy
    allowed    none    none    not stop    not warn    blank

The release ballot rules open the warning dialog for an empty contest under blank vote policy warn
    [Tags]    scope:contest.presentation    field:blank_vote_policy    layer:core-library
    [Template]    An empty contest under blank vote policy
    warn    none    errors.implicit.blankVote    not stop    warn    blank

The release ballot rules give a blank vote message without a dialog under blank vote policy warn-only-in-review
    [Tags]    scope:contest.presentation    field:blank_vote_policy    layer:core-library
    [Template]    An empty contest under blank vote policy
    warn-only-in-review    none    errors.implicit.blankVote    not stop    not warn    blank

The release ballot rules stop the voter on an empty contest under blank vote policy not-allowed
    [Tags]    scope:contest.presentation    field:blank_vote_policy    layer:core-library
    [Template]    An empty contest under blank vote policy
    not-allowed    errors.implicit.blankVote    none    stop    not warn    invalid

The release ballot rules let an over-voted contest through without a dialog under invalid vote policy allowed
    [Tags]    scope:contest.presentation    field:invalid_vote_policy    layer:core-library
    [Template]    An over-voted contest under invalid vote policy
    allowed    not stop    not warn

The release ballot rules open the warning dialog for an over-voted contest under invalid vote policy warn
    [Tags]    scope:contest.presentation    field:invalid_vote_policy    layer:core-library
    [Template]    An over-voted contest under invalid vote policy
    warn    not stop    warn

The release ballot rules open the warning dialog for an over-voted contest under invalid vote policy warn-invalid-implicit-and-explicit
    [Tags]    scope:contest.presentation    field:invalid_vote_policy    layer:core-library
    [Template]    An over-voted contest under invalid vote policy
    warn-invalid-implicit-and-explicit    not stop    warn

The release ballot rules stop the voter on an over-voted contest under invalid vote policy not-allowed
    [Tags]    scope:contest.presentation    field:invalid_vote_policy    layer:core-library
    [Template]    An over-voted contest under invalid vote policy
    not-allowed    stop    warn

The release ballot rules let an over-voted contest through without a dialog under invalid vote policy allowed-with-exclusive-explicit
    [Tags]    scope:contest.presentation    field:invalid_vote_policy    layer:core-library
    [Template]    An over-voted contest under invalid vote policy
    allowed-with-exclusive-explicit    not stop    not warn

The release ballot rules accept the explicit invalid option without a message under invalid vote policy allowed
    [Tags]    scope:contest.presentation    field:invalid_vote_policy    layer:core-library
    [Template]    Marking only the explicit invalid option under invalid vote policy
    allowed    none    none    not stop    not warn

The release ballot rules open no dialog for the explicit invalid option under invalid vote policy warn
    [Tags]    scope:contest.presentation    field:invalid_vote_policy    layer:core-library
    [Template]    Marking only the explicit invalid option under invalid vote policy
    warn    none    none    not stop    not warn

The release ballot rules open the warning dialog for the explicit invalid option under invalid vote policy warn-invalid-implicit-and-explicit
    [Tags]    scope:contest.presentation    field:invalid_vote_policy    layer:core-library
    [Template]    Marking only the explicit invalid option under invalid vote policy
    warn-invalid-implicit-and-explicit    none    errors.explicit.alert    not stop    warn

The release ballot rules stop the voter on the explicit invalid option under invalid vote policy not-allowed
    [Tags]    scope:contest.presentation    field:invalid_vote_policy    layer:core-library
    [Template]    Marking only the explicit invalid option under invalid vote policy
    not-allowed    errors.explicit.notAllowed    none    stop    warn

The release ballot rules accept the explicit invalid option without a message under invalid vote policy allowed-with-exclusive-explicit
    [Tags]    scope:contest.presentation    field:invalid_vote_policy    layer:core-library
    [Template]    Marking only the explicit invalid option under invalid vote policy
    allowed-with-exclusive-explicit    none    none    not stop    not warn

A malformed selection file is reported as a runner failure, not as a parse error
    [Tags]    harness    layer:core-library
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    When the administrator publishes the ballot
    Then checking a selection file that is not JSON should fail because exited 1

*** Keywords ***
Three marks in a two-seat contest under over-vote policy
    [Arguments]    ${policy}    ${stopped}    ${warned}    ${alerts}
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest setting presentation.over_vote_policy is ${policy}
    When the voter marks Alice, Bob and Carol
    Then the ballot rules should ${stopped} the voter before continuing
    And the ballot rules should ${warned} the voter before continuing
    And the contest errors should be errors.implicit.selectedMax
    And the contest alerts should be ${alerts}
    And the contest should count as invalid

One mark in a two-seat contest under under-vote policy
    [Arguments]    ${policy}    ${alerts}    ${warned}
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest setting presentation.under_vote_policy is ${policy}
    When the voter marks Alice
    Then the contest alerts should be ${alerts}
    And the contest errors should be none
    And the ballot rules should ${warned} the voter before continuing
    And the ballot rules should not stop the voter before continuing
    And the contest should count as valid

An empty contest under blank vote policy
    [Arguments]    ${policy}    ${errors}    ${alerts}    ${stopped}    ${warned}    ${state}
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest setting presentation.blank_vote_policy is ${policy}
    When the voter marks nothing
    Then the contest errors should be ${errors}
    And the contest alerts should be ${alerts}
    And the ballot rules should ${stopped} the voter before continuing
    And the ballot rules should ${warned} the voter before continuing
    And the contest should count as ${state}

An over-voted contest under invalid vote policy
    [Arguments]    ${policy}    ${stopped}    ${warned}
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest setting presentation.invalid_vote_policy is ${policy}
    When the voter marks Alice, Bob and Carol
    Then the contest errors should be errors.implicit.selectedMax
    And the ballot rules should ${stopped} the voter before continuing
    And the ballot rules should ${warned} the voter before continuing
    And the contest should count as invalid

Marking only the explicit invalid option under invalid vote policy
    [Arguments]    ${policy}    ${errors}    ${alerts}    ${stopped}    ${warned}
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest also offers an explicit invalid option Spoil
    And the contest setting presentation.invalid_vote_policy is ${policy}
    When the voter marks only the explicit invalid option Spoil
    Then the contest errors should be ${errors}
    And the contest alerts should be ${alerts}
    And the ballot rules should ${stopped} the voter before continuing
    And the ballot rules should ${warned} the voter before continuing
    And the contest should count as invalid
