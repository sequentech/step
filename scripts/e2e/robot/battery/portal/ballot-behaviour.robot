# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Ballot behaviour in the release voting portal: what the voting screen lets the
...              voter mark, what Next answers, what the review notes, and what the challenged
...              ballot means when it is opened outside the portal. Each case is one event whose
...              elections differ only in the setting under test, so one import, key ceremony and
...              publication serve every value; one voter visits the elections in turn. Every
...              path ends in a challenged ballot read by stored candidate ids, or in a real cast
...              and its receipt. Marks are made only through the options the screen offers.
Resource         voter-review.resource
Library          BallotLayout.py
Library          BallotBehaviour.py
Test Teardown    Close the voter session and the fixture
Test Tags        lane-browser    nightly    layer:portal-behaviour
Test Timeout     20 minutes


*** Test Cases ***
BB1 Each blank vote policy answers an empty contest in its own way
    [Tags]    scope:contest.presentation
    Given a council event for one voter
    And a council election "Blank allowed" whose contest setting "presentation.blank_vote_policy" is allowed
    And a council election "Blank warned" whose contest setting "presentation.blank_vote_policy" is warn
    And a council election "Blank noted" whose contest setting "presentation.blank_vote_policy" is warn-only-in-review
    And a council election "Blank refused" whose contest setting "presentation.blank_vote_policy" is not-allowed
    And every contest setting "min_votes" is 0
    And every contest setting "presentation.under_vote_policy" is allowed
    When the voter signs in with every election open
    And the voter opens "Blank allowed" and starts voting
    And the voter presses Next
    Then Next should lead to the review
    And the review should note nothing
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=nobody    flags=none    errors=none    alerts=none
    When the voter returns to the election list
    And the voter opens "Blank warned" and starts voting
    And the voter presses Next
    Then Next should lead to a warning "Review your ballot" the voter may continue past
    When the voter continues past the warning
    Then the review should note "You have not selected any candidate."
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=nobody    flags=none    errors=none    alerts=errors.implicit.blankVote
    When the voter returns to the election list
    And the voter opens "Blank noted" and starts voting
    And the voter presses Next
    Then Next should lead to the review
    And the review should note "You have not selected any candidate."
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=nobody    flags=none    errors=none    alerts=errors.implicit.blankVote
    When the voter returns to the election list
    And the voter opens "Blank refused" and starts voting
    And the voter presses Next
    Then Next should lead to a refusal "Invalid or blank vote"
    When the voter goes back to the ballot
    And the voter marks Alice
    And the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=Alice    flags=none    errors=none

BB2 Each invalid vote policy answers the explicit invalid option in its own way
    [Tags]    scope:contest.presentation    scope:candidate.presentation
    Given a council event for one voter
    And a council election "Invalid allowed" whose contest setting "presentation.invalid_vote_policy" is allowed
    And a council election "Invalid exclusive" whose contest setting "presentation.invalid_vote_policy" is allowed-with-exclusive-explicit
    And a council election "Invalid warned" whose contest setting "presentation.invalid_vote_policy" is warn
    And a council election "Invalid alerted" whose contest setting "presentation.invalid_vote_policy" is warn-invalid-implicit-and-explicit
    And a council election "Invalid refused" whose contest setting "presentation.invalid_vote_policy" is not-allowed
    And every contest offers an explicit invalid option "Invalid vote"
    And every contest setting "min_votes" is 0
    And every contest setting "presentation.under_vote_policy" is allowed
    And every contest setting "presentation.over_vote_policy" is allowed-with-msg
    When the voter signs in with every election open
    And the voter opens "Invalid allowed" and starts voting
    And the voter marks Invalid vote, Alice
    Then the marked options should be Invalid vote, Alice
    When the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=Alice    flags=explicitly invalid
    When the voter returns to the election list
    And the voter opens "Invalid exclusive" and starts voting
    And the voter marks Invalid vote, Alice
    Then the marked options should be Alice
    When the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=Alice    flags=none    errors=none
    When the voter returns to the election list
    And the voter opens "Invalid warned" and starts voting
    And the voter marks Invalid vote
    And the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=nobody    flags=explicitly invalid    errors=none    alerts=none
    When the voter returns to the election list
    And the voter opens "Invalid alerted" and starts voting
    And the voter marks Invalid vote
    And the voter presses Next
    Then Next should lead to a warning "Review your ballot" the voter may continue past
    When the voter continues past the warning
    Then the review should note "Selection marked will be considered invalid vote."
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=nobody    flags=explicitly invalid    errors=none    alerts=errors.explicit.alert
    When the voter returns to the election list
    And the voter opens "Invalid refused" and starts voting
    And the voter marks Invalid vote
    And the voter presses Next
    Then Next should lead to a refusal "Invalid or blank vote"
    When the voter goes back to the ballot
    And the voter unmarks Invalid vote
    And the voter marks Alice
    And the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=Alice    flags=none    errors=none

BB3 Packed contests: whole blank ballots and the decline control follow the election
    [Tags]    scope:election.presentation    scope:event.presentation
    Given a council event for one voter
    And the event setting "presentation.contest_encryption_policy" is multiple-contests
    And a council election "Whole blank on" whose setting "presentation.blank_ballots_policy" is enabled
    And a council election "Whole blank off" whose setting "presentation.blank_ballots_policy" is disabled
    And a council election "Decline offered" whose setting "presentation.decline_to_vote_policy" is enabled
    And a council election "Decline withheld" whose setting "presentation.decline_to_vote_policy" is disabled
    And the election Whole blank on setting "presentation.decline_to_vote_policy" is disabled
    And the election Whole blank off setting "presentation.decline_to_vote_policy" is disabled
    And the election Decline offered setting "presentation.blank_ballots_policy" is disabled
    And the election Decline withheld setting "presentation.blank_ballots_policy" is disabled
    And every contest setting "min_votes" is 0
    And every contest setting "presentation.blank_vote_policy" is allowed
    And every contest setting "presentation.under_vote_policy" is allowed
    When the voter signs in with every election open
    And the voter opens "Whole blank on" and starts voting
    And the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=nobody    flags=blank
    When the voter returns to the election list
    And the voter opens "Whole blank off" and starts voting
    And the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=nobody    flags=none
    When the voter returns to the election list
    And the voter opens the election "Decline offered"
    Then the start screen should offer the decline to vote control
    When the voter starts voting
    And the voter marks Alice
    And the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=Alice    flags=none
    When the voter returns to the election list
    And the voter opens the election "Decline withheld"
    Then the start screen should not offer the decline to vote control
    When the voter starts voting
    And the voter marks Alice
    And the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=Alice    flags=none

BB4 A write-in field is offered only where write-ins are allowed
    [Tags]    scope:contest.presentation    scope:candidate.presentation
    Given a council event for one voter
    And a council election "Write-ins allowed" whose contest setting "presentation.allow_writeins" is true
    And a council election "Write-ins closed" whose contest setting "presentation.allow_writeins" is false
    And every contest offers a write-in option "Write-in"
    When the voter signs in with every election open
    And the voter opens "Write-ins allowed" and starts voting
    Then Write-in should offer a write-in field
    When the voter writes in "Zoë Park" for Write-in
    And the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=Write-in    write_ins=Write-in: ZOE PARK    flags=none
    When the voter returns to the election list
    And the voter opens "Write-ins closed" and starts voting
    Then Write-in should offer no write-in field
    When the voter marks Alice
    And the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=Alice    write_ins=none    flags=none

BB5 Duplicated ranks and preference gaps are warned about or refused as the contest says
    [Tags]    scope:contest.presentation    scope:contest
    Given a council event for one voter
    And a council election "Ties warned" whose contest setting "presentation.duplicated_rank_policy" is allowed-warn-and-dialog
    And a council election "Ties refused" whose contest setting "presentation.duplicated_rank_policy" is not-allowed-warn-and-dialog
    And a council election "Gaps warned" whose contest setting "presentation.preference_gaps_policy" is allowed-warn-and-dialog
    And a council election "Gaps refused" whose contest setting "presentation.preference_gaps_policy" is not-allowed-warn-and-dialog
    And every contest setting "counting_algorithm" is instant-runoff
    And every contest setting "max_votes" is 3
    And every contest setting "min_votes" is 0
    And every contest setting "presentation.under_vote_policy" is allowed
    When the voter signs in with every election open
    And the voter opens "Ties warned" and starts voting
    And the voter ranks Alice first
    And the voter ranks Bob first
    And the voter presses Next
    Then Next should lead to a warning "Invalid or blank vote" the voter may continue past
    When the voter continues past the warning
    And the voter challenges the ballot and it opens
    Then the challenged ballot should read    ranks=Alice 1, Bob 1    errors=errors.implicit.duplicatedPosition
    When the voter returns to the election list
    And the voter opens "Ties refused" and starts voting
    And the voter ranks Alice first
    And the voter ranks Bob first
    And the voter presses Next
    Then Next should lead to a refusal "Invalid or blank vote"
    When the voter goes back to the ballot
    And the voter ranks Bob second
    And the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    ranks=Alice 1, Bob 2    errors=none
    When the voter returns to the election list
    And the voter opens "Gaps warned" and starts voting
    And the voter ranks Alice second
    And the voter presses Next
    Then Next should lead to a warning "Invalid or blank vote" the voter may continue past
    When the voter continues past the warning
    And the voter challenges the ballot and it opens
    Then the challenged ballot should read    ranks=Alice 2    errors=errors.implicit.preferenceOrderWithGaps
    When the voter returns to the election list
    And the voter opens "Gaps refused" and starts voting
    And the voter ranks Alice second
    And the voter presses Next
    Then Next should lead to a refusal "Invalid or blank vote"
    When the voter goes back to the ballot
    And the voter ranks Alice first
    And the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    ranks=Alice 1    errors=none

BB6 Each over-vote policy answers a third mark in a two-seat contest in its own way
    [Tags]    scope:contest.presentation    scope:contest
    Given a council event for one voter
    And a council election "Over noted" whose contest setting "presentation.over_vote_policy" is allowed-with-msg
    And a council election "Over alerted" whose contest setting "presentation.over_vote_policy" is allowed-with-msg-and-alert
    And a council election "Over refused" whose contest setting "presentation.over_vote_policy" is not-allowed-with-msg-and-alert
    And a council election "Over disabled" whose contest setting "presentation.over_vote_policy" is not-allowed-with-msg-and-disable
    And every contest setting "max_votes" is 2
    And every contest setting "presentation.under_vote_policy" is allowed
    When the voter signs in with every election open
    And the voter opens "Over noted" and starts voting
    And the voter marks Alice, Bob, Carol
    Then the marked options should be Alice, Bob, Carol
    When the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=Alice, Bob, Carol    errors=errors.implicit.selectedMax
    When the voter returns to the election list
    And the voter opens "Over alerted" and starts voting
    And the voter marks Alice, Bob, Carol
    Then the marked options should be Alice, Bob, Carol
    When the voter presses Next
    Then Next should lead to a warning "Invalid or blank vote" the voter may continue past
    When the voter continues past the warning
    And the voter challenges the ballot and it opens
    Then the challenged ballot should read    selected=Alice, Bob, Carol    errors=errors.implicit.selectedMax
    When the voter returns to the election list
    And the voter opens "Over refused" and starts voting
    And the voter marks Alice, Bob, Carol
    Then the marked options should be Alice, Bob, Carol
    When the voter presses Next
    Then Next should lead to a refusal "Invalid or blank vote"
    When the voter goes back to the ballot
    And the voter unmarks Carol
    And the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=Alice, Bob    errors=none
    When the voter returns to the election list
    And the voter opens "Over disabled" and starts voting
    And the voter marks Alice, Bob, Carol
    Then the marked options should be Alice, Bob
    When the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=Alice, Bob    errors=none

BB7 Lists-only and disabled checking leave the candidates without checkboxes
    [Tags]    scope:contest.presentation    scope:candidate
    Given a council event for one voter
    And a council election "Lists only" whose contest setting "presentation.enable_checkable_lists" is allow-selecting-lists
    And a council election "Nothing checkable" whose contest setting "presentation.enable_checkable_lists" is disabled
    And every candidate is on the council-list list
    And every contest setting "min_votes" is 0
    And every contest setting "presentation.blank_vote_policy" is allowed
    And every contest setting "presentation.under_vote_policy" is allowed
    When the voter signs in with every election open
    And the voter opens "Lists only" and starts voting
    Then the candidates should have no checkboxes
    And the candidate list should have a checkbox of its own
    When the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=nobody    flags=none
    When the voter returns to the election list
    And the voter opens "Nothing checkable" and starts voting
    Then the candidates should have no checkboxes
    And the candidate list should not have a checkbox of its own
    When the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=nobody    flags=none

BB8 A gold-level election asks the voter to sign in again before the cast is stored
    [Tags]    scope:election.presentation
    Given a council event for one voter
    And a council election "Gold level" whose setting "presentation.cast_vote_gold_level" is gold-level
    And a council election "Plain level" whose setting "presentation.cast_vote_gold_level" is no-gold-level
    And every election setting "presentation.cast_vote_confirm" is false
    When the voter signs in with every election open
    And the voter opens "Plain level" and starts voting
    And the voter marks Alice
    And the voter presses Next
    And the voter casts the ballot from the review
    Then casting should lead to the receipt
    And the receipt for "Plain level" should show a ballot ID
    When the voter returns to the election list
    And the voter opens "Gold level" and starts voting
    And the voter marks Alice
    And the voter presses Next
    And the voter casts the ballot from the review
    Then casting should lead to the login form
    When the voter signs in again to confirm the cast
    Then the receipt for "Gold level" should show a ballot ID
    And the event should store exactly the ballots on the receipts


*** Keywords ***
A council event for one voter
    A synthetic election event with 1 eligible voters
    The event realm asks voters for a plain password
    A fresh browser session is opened for the voter

The voter signs in with every election open
    The administrator imports the election event
    The effective configuration is recorded in the log
    The administrator prepares the event and opens online voting in every election
    The voter signs in to the voting portal
