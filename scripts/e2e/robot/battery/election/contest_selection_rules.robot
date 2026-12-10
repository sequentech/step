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
Test Tags        lane-core    layer:core-library

*** Test Cases ***
Over-vote policy allowed records a third mark in a two-seat contest without any message
    [Tags]    scope:contest.presentation    field:over_vote_policy
    [Template]    Three marks in a two-seat contest under over-vote policy
    allowed    not be stopped    not be warned    none

Over-vote policy allowed-with-msg shows a message for a third mark but neither warns nor stops
    [Tags]    scope:contest.presentation    field:over_vote_policy
    [Template]    Three marks in a two-seat contest under over-vote policy
    allowed-with-msg    not be stopped    not be warned    errors.implicit.selectedMax

Over-vote policy allowed-with-msg-and-alert warns about a third mark but lets the voter continue
    [Tags]    scope:contest.presentation    field:over_vote_policy
    [Template]    Three marks in a two-seat contest under over-vote policy
    allowed-with-msg-and-alert    not be stopped    be warned    errors.implicit.selectedMax

Over-vote policy not-allowed-with-msg-and-alert stops the voter after a third mark
    [Tags]    scope:contest.presentation    field:over_vote_policy
    [Template]    Three marks in a two-seat contest under over-vote policy
    not-allowed-with-msg-and-alert    be stopped    not be warned    errors.implicit.selectedMax

Over-vote policy not-allowed-with-msg-and-disable reports a third mark without a dialog
    [Tags]    scope:contest.presentation    field:over_vote_policy
    [Template]    Three marks in a two-seat contest under over-vote policy
    not-allowed-with-msg-and-disable    not be stopped    not be warned    errors.implicit.selectedMax

Over-vote policy not-allowed-with-msg-and-disable tells the voter the limit is reached at exactly two marks
    [Tags]    scope:contest.presentation    field:over_vote_policy
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest setting presentation.over_vote_policy is not-allowed-with-msg-and-disable
    When the voter marks Alice and Bob
    Then the contest alerts should be errors.implicit.overVoteDisabled
    And the contest errors should be none
    And the contest should count as valid

Without an over-vote policy a third mark warns as allowed-with-msg-and-alert does
    [Tags]    scope:contest.presentation    field:over_vote_policy    value:absent
    [Template]    Three marks in a two-seat contest under over-vote policy
    <absent>    not be stopped    be warned    errors.implicit.selectedMax

Under-vote policy allowed says nothing when one of two seats is filled
    [Tags]    scope:contest.presentation    field:under_vote_policy
    [Template]    One mark in a two-seat contest under under-vote policy
    allowed    none    not be warned

Under-vote policy warn notes one unfilled seat without a dialog
    [Tags]    scope:contest.presentation    field:under_vote_policy
    [Template]    One mark in a two-seat contest under under-vote policy
    warn    errors.implicit.underVote    not be warned

Under-vote policy warn-only-in-review notes one unfilled seat without a dialog
    [Tags]    scope:contest.presentation    field:under_vote_policy
    [Template]    One mark in a two-seat contest under under-vote policy
    warn-only-in-review    errors.implicit.underVote    not be warned

Under-vote policy warn-and-alert opens the warning dialog when one of two seats is filled
    [Tags]    scope:contest.presentation    field:under_vote_policy
    [Template]    One mark in a two-seat contest under under-vote policy
    warn-and-alert    errors.implicit.underVote    be warned

Under-vote policy warn-and-confirm-in-review leaves the dialog to the review screen
    [Tags]    scope:contest.presentation    field:under_vote_policy
    [Template]    One mark in a two-seat contest under under-vote policy
    warn-and-confirm-in-review    errors.implicit.underVote    not be warned

Under-vote policy warn-and-alert stays silent once both seats are filled
    [Tags]    scope:contest.presentation    field:under_vote_policy
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest setting presentation.under_vote_policy is warn-and-alert
    When the voter marks Alice and Bob
    Then the contest alerts should be none
    And the voter should not be warned before continuing
    And the contest should count as valid

Blank vote policy allowed accepts an empty contest as blank
    [Tags]    scope:contest.presentation    field:blank_vote_policy
    [Template]    An empty contest under blank vote policy
    allowed    none    none    not be stopped    not be warned    blank

Blank vote policy warn opens the warning dialog for an empty contest
    [Tags]    scope:contest.presentation    field:blank_vote_policy
    [Template]    An empty contest under blank vote policy
    warn    none    errors.implicit.blankVote    not be stopped    be warned    blank

Blank vote policy warn-only-in-review notes an empty contest without a dialog
    [Tags]    scope:contest.presentation    field:blank_vote_policy
    [Template]    An empty contest under blank vote policy
    warn-only-in-review    none    errors.implicit.blankVote    not be stopped    not be warned    blank

Blank vote policy not-allowed stops the voter on an empty contest
    [Tags]    scope:contest.presentation    field:blank_vote_policy
    [Template]    An empty contest under blank vote policy
    not-allowed    errors.implicit.blankVote    none    be stopped    not be warned    invalid

Invalid vote policy allowed lets an over-voted contest through silently
    [Tags]    scope:contest.presentation    field:invalid_vote_policy
    [Template]    An over-voted contest under invalid vote policy
    allowed    not be stopped    not be warned

Invalid vote policy warn warns about an over-voted contest
    [Tags]    scope:contest.presentation    field:invalid_vote_policy
    [Template]    An over-voted contest under invalid vote policy
    warn    not be stopped    be warned

Invalid vote policy warn-invalid-implicit-and-explicit warns about an over-voted contest
    [Tags]    scope:contest.presentation    field:invalid_vote_policy
    [Template]    An over-voted contest under invalid vote policy
    warn-invalid-implicit-and-explicit    not be stopped    be warned

Invalid vote policy not-allowed stops the voter on an over-voted contest
    [Tags]    scope:contest.presentation    field:invalid_vote_policy
    [Template]    An over-voted contest under invalid vote policy
    not-allowed    be stopped    be warned

Invalid vote policy allowed-with-exclusive-explicit lets an over-voted contest through silently
    [Tags]    scope:contest.presentation    field:invalid_vote_policy
    [Template]    An over-voted contest under invalid vote policy
    allowed-with-exclusive-explicit    not be stopped    not be warned

Invalid vote policy allowed accepts the explicit invalid option without a message
    [Tags]    scope:contest.presentation    field:invalid_vote_policy
    [Template]    Marking only the explicit invalid option under invalid vote policy
    allowed    none    none    not be stopped    not be warned

Invalid vote policy warn does not warn about the explicit invalid option
    [Tags]    scope:contest.presentation    field:invalid_vote_policy
    [Template]    Marking only the explicit invalid option under invalid vote policy
    warn    none    none    not be stopped    not be warned

Invalid vote policy warn-invalid-implicit-and-explicit warns about the explicit invalid option
    [Tags]    scope:contest.presentation    field:invalid_vote_policy
    [Template]    Marking only the explicit invalid option under invalid vote policy
    warn-invalid-implicit-and-explicit    none    errors.explicit.alert    not be stopped    be warned

Invalid vote policy not-allowed stops the voter on the explicit invalid option
    [Tags]    scope:contest.presentation    field:invalid_vote_policy
    [Template]    Marking only the explicit invalid option under invalid vote policy
    not-allowed    errors.explicit.notAllowed    none    be stopped    be warned

Invalid vote policy allowed-with-exclusive-explicit accepts the explicit invalid option without a message
    [Tags]    scope:contest.presentation    field:invalid_vote_policy
    [Template]    Marking only the explicit invalid option under invalid vote policy
    allowed-with-exclusive-explicit    none    none    not be stopped    not be warned

A malformed selection file is reported as a runner failure, not as a parse error
    [Tags]    harness
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    When the administrator publishes the ballot
    Then checking a selection file that is not JSON should fail because exited 1

*** Keywords ***
Three marks in a two-seat contest under over-vote policy
    [Arguments]    ${policy}    ${stopped}    ${warned}    ${alerts}
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest setting presentation.over_vote_policy is ${policy}
    When the voter marks Alice, Bob and Carol
    Then the voter should ${stopped} before continuing
    And the voter should ${warned} before continuing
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
    And the voter should ${warned} before continuing
    And the voter should not be stopped before continuing
    And the contest should count as valid

An empty contest under blank vote policy
    [Arguments]    ${policy}    ${errors}    ${alerts}    ${stopped}    ${warned}    ${state}
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest setting presentation.blank_vote_policy is ${policy}
    When the voter marks nothing
    Then the contest errors should be ${errors}
    And the contest alerts should be ${alerts}
    And the voter should ${stopped} before continuing
    And the voter should ${warned} before continuing
    And the contest should count as ${state}

An over-voted contest under invalid vote policy
    [Arguments]    ${policy}    ${stopped}    ${warned}
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest setting presentation.invalid_vote_policy is ${policy}
    When the voter marks Alice, Bob and Carol
    Then the contest errors should be errors.implicit.selectedMax
    And the voter should ${stopped} before continuing
    And the voter should ${warned} before continuing
    And the contest should count as invalid

Marking only the explicit invalid option under invalid vote policy
    [Arguments]    ${policy}    ${errors}    ${alerts}    ${stopped}    ${warned}
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest also offers an explicit invalid option Spoil
    And the contest setting presentation.invalid_vote_policy is ${policy}
    When the voter marks only the explicit invalid option Spoil
    Then the contest errors should be ${errors}
    And the contest alerts should be ${alerts}
    And the voter should ${stopped} before continuing
    And the voter should ${warned} before continuing
    And the contest should count as invalid
