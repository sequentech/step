# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Ballot behaviour in the OVCS voting portal: what the voting screen lets the
...              voter mark, what Next answers, what the review notes, and what the challenged
...              ballot means when it is opened outside the portal. Each case is one event whose
...              elections differ only in the setting under test, so one import, key ceremony and
...              publication serve every value; one voter visits the elections in turn. Every
...              path ends in a challenged ballot read by stored candidate ids, or in a real cast
...              and its receipt. Marks are made only through the options the screen offers.
Resource         voter-review.resource
Resource         shared-events.resource
Library          BallotLayout.py
Library          BallotBehaviour.py
Library          instructions.py
Test Teardown    Close the voter session and the fixture
Test Tags        lane-browser    nightly    layer:portal-behaviour
Test Timeout     25 minutes


*** Test Cases ***
BB1a Allowed blank vote: an empty contest reaches the review with no note
    [Tags]    scope:contest.presentation    shared-event:blank-policies
    Given the "Blank allowed" election of the shared blank-policies event
    When the voter opens the ballot of "Blank allowed"
    And the voter presses Next
    Then Next should lead to the review
    And the review should note nothing
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=nobody    flags=none    errors=none    alerts=none

BB1b Warned blank vote: an empty contest is warned about at Next and noted on the review
    [Tags]    scope:contest.presentation    shared-event:blank-policies
    Given the "Blank warned" election of the shared blank-policies event
    When the voter opens the ballot of "Blank warned"
    And the voter presses Next
    Then Next should lead to a warning "Review your ballot" the voter may continue past
    When the voter continues past the warning
    Then the review should note    severity=Information    message=You have not selected any candidate.    key=errors.implicit.blankVote
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=nobody    flags=none    errors=none    alerts=errors.implicit.blankVote

BB1c Blank vote noted only in review: no dialog at Next, the review notes the empty contest
    [Tags]    scope:contest.presentation    shared-event:blank-policies
    Given the "Blank noted" election of the shared blank-policies event
    When the voter opens the ballot of "Blank noted"
    And the voter presses Next
    Then Next should lead to the review
    And the review should note    severity=Information    message=You have not selected any candidate.    key=errors.implicit.blankVote
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=nobody    flags=none    errors=none    alerts=errors.implicit.blankVote

BB1d Refused blank vote: an empty contest is refused at Next until the voter marks someone
    [Tags]    scope:contest.presentation    shared-event:blank-policies
    Given the "Blank refused" election of the shared blank-policies event
    When the voter opens the ballot of "Blank refused"
    And the voter presses Next
    Then Next should lead to a refusal "Your vote is invalid or blank"
    When the voter goes back to the ballot
    And the voter marks Alice
    And the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=Alice    flags=none    errors=none

BB2a Allowed invalid vote: the explicit invalid mark and Alice both stay marked and decode as explicitly invalid
    [Tags]    scope:contest.presentation    scope:candidate.presentation    shared-event:invalid-policies
    Given the "Invalid allowed" election of the shared invalid-policies event
    When the voter opens the ballot of "Invalid allowed"
    And the voter marks Invalid vote, Alice
    Then the marked options should be Invalid vote, Alice
    When the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=Alice    flags=explicitly invalid

BB2b Exclusive explicit invalid vote: the same clicks leave only Alice, decoded as a valid vote
    [Tags]    scope:contest.presentation    scope:candidate.presentation    shared-event:invalid-policies
    Given the "Invalid exclusive" election of the shared invalid-policies event
    When the voter opens the ballot of "Invalid exclusive"
    And the voter marks Invalid vote, Alice
    Then the marked options should be Alice
    When the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=Alice    flags=none    errors=none

BB2c Warned invalid vote: the explicit invalid mark alone reaches the review, as under allowed
    [Tags]    scope:contest.presentation    scope:candidate.presentation    shared-event:invalid-policies
    Given the "Invalid warned" election of the shared invalid-policies event
    When the voter opens the ballot of "Invalid warned"
    And the voter marks Invalid vote
    And the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=nobody    flags=explicitly invalid    errors=none    alerts=none

BB2d Invalid vote alerted: the explicit invalid mark alone is warned about and noted on the review
    [Tags]    scope:contest.presentation    scope:candidate.presentation    shared-event:invalid-policies
    Given the "Invalid alerted" election of the shared invalid-policies event
    When the voter opens the ballot of "Invalid alerted"
    And the voter marks Invalid vote
    And the voter presses Next
    Then Next should lead to a warning "Review your ballot" the voter may continue past
    When the voter continues past the warning
    Then the review should note    severity=Information    message=This selection will be counted as an invalid vote    key=errors.explicit.alert
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=nobody    flags=explicitly invalid    errors=none    alerts=errors.explicit.alert

BB2e Refused invalid vote: the explicit invalid mark is refused at Next until the voter replaces it
    [Tags]    scope:contest.presentation    scope:candidate.presentation    shared-event:invalid-policies
    Given the "Invalid refused" election of the shared invalid-policies event
    When the voter opens the ballot of "Invalid refused"
    And the voter marks Invalid vote
    And the voter presses Next
    Then Next should lead to a refusal "Your vote is invalid or blank"
    When the voter goes back to the ballot
    And the voter unmarks Invalid vote
    And the voter marks Alice
    And the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=Alice    flags=none    errors=none

BB2f Allowed invalid vote: a second mark in a one-seat contest reaches the review with no dialog
    [Tags]    scope:contest.presentation    shared-event:invalid-policies
    Given the "Over-vote, invalid allowed" election of the shared invalid-policies event
    When the voter opens the ballot of "Over-vote, invalid allowed"
    And the voter marks Alice, Bob
    Then the marked options should be Alice, Bob
    When the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=Alice, Bob    flags=none    errors=errors.implicit.selectedMax

BB2g Warned invalid vote: the same second mark is warned about at Next
    [Tags]    scope:contest.presentation    shared-event:invalid-policies
    Given the "Over-vote, invalid warned" election of the shared invalid-policies event
    When the voter opens the ballot of "Over-vote, invalid warned"
    And the voter marks Alice, Bob
    Then the marked options should be Alice, Bob
    When the voter presses Next
    Then Next should lead to a warning "Your vote is invalid or blank" the voter may continue past
    When the voter continues past the warning
    And the voter challenges the ballot and it opens
    Then the challenged ballot should read    selected=Alice, Bob    flags=none    errors=errors.implicit.selectedMax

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
    And the review should show the empty choice as "Blank ballot"
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=nobody    flags=blank
    When the voter returns to the election list
    And the voter opens "Whole blank off" and starts voting
    And the voter presses Next
    Then Next should lead to the review
    And the review should show the empty choice as "Blank Vote"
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

BB4 A write-in field is offered only where write-ins are allowed, and reads the same in base32 and UTF-8
    [Tags]    scope:contest.presentation    scope:candidate.presentation
    Given a council event for one voter
    And a council election "Write-ins allowed" whose contest setting "presentation.allow_writeins" is true
    And a council election "Write-ins closed" whose contest setting "presentation.allow_writeins" is false
    And a council election "Write-ins in UTF-8" whose contest setting "presentation.allow_writeins" is true
    And in "Write-ins allowed", the contest setting "presentation.base32_writeins" is true
    And in "Write-ins in UTF-8", the contest setting "presentation.base32_writeins" is false
    And every contest offers a write-in option "Write-in"
    And in "Write-ins closed", the candidate Write-in setting "presentation.is_write_in" is false
    When the voter signs in with every election open
    And the voter opens "Write-ins allowed" and starts voting
    Then Write-in should offer a write-in field
    When the voter writes in "Zoë Park" for Write-in
    And the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=Write-in    write_ins=Write-in: ZOE PARK    flags=none
    And the write-in should decode only with base32
    When the voter returns to the election list
    And the voter opens "Write-ins closed" and starts voting
    Then Write-in should offer no write-in field
    When the voter marks Alice
    And the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=Alice    write_ins=none    flags=none
    When the voter returns to the election list
    And the voter opens "Write-ins in UTF-8" and starts voting
    Then Write-in should offer a write-in field
    When the voter writes in "Zoë Park" for Write-in
    And the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=Write-in    write_ins=Write-in: ZOE PARK    flags=none
    And the write-in should decode only with UTF-8

BB5a Duplicated ranks allowed with a warning: Alice and Bob both first are warned about and kept
    [Tags]    scope:contest.presentation    scope:contest    shared-event:rank-policies
    Given the "Ties warned" election of the shared rank-policies event
    When the voter opens the ballot of "Ties warned"
    And the voter ranks Alice first
    And the voter ranks Bob first
    And the voter presses Next
    Then Next should lead to a warning "Your vote is invalid or blank" the voter may continue past
    When the voter continues past the warning
    And the voter challenges the ballot and it opens
    Then the challenged ballot should read    ranks=Alice 1, Bob 1    errors=errors.implicit.duplicatedPosition

BB5b Duplicated ranks refused: Alice and Bob both first are refused at Next until Bob is second
    [Tags]    scope:contest.presentation    scope:contest    shared-event:rank-policies
    Given the "Ties refused" election of the shared rank-policies event
    When the voter opens the ballot of "Ties refused"
    And the voter ranks Alice first
    And the voter ranks Bob first
    And the voter presses Next
    Then Next should lead to a refusal "Your vote is invalid or blank"
    When the voter goes back to the ballot
    And the voter ranks Bob second
    And the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    ranks=Alice 1, Bob 2    errors=none

BB5c Preference gaps allowed with a warning: Alice first and Bob third are warned about and kept
    [Tags]    scope:contest.presentation    scope:contest    shared-event:rank-policies
    Given the "Gaps warned" election of the shared rank-policies event
    When the voter opens the ballot of "Gaps warned"
    And the voter ranks Alice first
    And the voter ranks Bob third
    And the voter presses Next
    Then Next should lead to a warning "Your vote is invalid or blank" the voter may continue past
    When the voter continues past the warning
    And the voter challenges the ballot and it opens
    Then the challenged ballot should read    ranks=Alice 1, Bob 3    errors=errors.implicit.preferenceOrderWithGaps

BB5d Preference gaps refused: Alice first and Bob third are refused at Next until Bob is second
    [Tags]    scope:contest.presentation    scope:contest    shared-event:rank-policies
    Given the "Gaps refused" election of the shared rank-policies event
    When the voter opens the ballot of "Gaps refused"
    And the voter ranks Alice first
    And the voter ranks Bob third
    And the voter presses Next
    Then Next should lead to a refusal "Your vote is invalid or blank"
    When the voter goes back to the ballot
    And the voter ranks Bob second
    And the voter presses Next
    Then Next should lead to the review
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    ranks=Alice 1, Bob 2    errors=none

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
    Then Next should lead to a warning "Your vote is invalid or blank" the voter may continue past
    When the voter continues past the warning
    And the voter challenges the ballot and it opens
    Then the challenged ballot should read    selected=Alice, Bob, Carol    errors=errors.implicit.selectedMax
    When the voter returns to the election list
    And the voter opens "Over refused" and starts voting
    And the voter marks Alice, Bob, Carol
    Then the marked options should be Alice, Bob, Carol
    When the voter presses Next
    Then Next should lead to a refusal "Your vote is invalid or blank"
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
    And the stored ballots should be    Plain level holds 1 ballot    Gold level holds 0 ballots
    When the voter signs in again to confirm the cast
    Then the receipt for "Gold level" should show a ballot ID
    And the event should store exactly the ballots on the receipts


BB9 The same empty ballot is accepted and cast under a blank-allowing contest but blocked at Next under a blank-refusing one, so the portal offers no way to cast it and nothing is stored
    [Tags]    scope:contest.presentation    expected-refusal
    Given a council event for one voter
    And a council election "Blank cast allowed" whose contest setting "presentation.blank_vote_policy" is allowed
    And a council election "Blank cast refused" whose contest setting "presentation.blank_vote_policy" is not-allowed
    And every contest setting "min_votes" is 0
    And every contest setting "presentation.under_vote_policy" is allowed
    And every contest setting "presentation.invalid_vote_policy" is allowed
    And every election setting "presentation.cast_vote_confirm" is false
    And every election setting "presentation.cast_vote_gold_level" is no-gold-level
    When the voter signs in with every election open
    And the voter opens "Blank cast allowed" and starts voting
    And the voter presses Next
    Then Next should lead to the review
    When the voter casts the ballot from the review
    Then casting should lead to the receipt
    And the receipt for "Blank cast allowed" should show a ballot ID
    When the voter returns to the election list
    And the voter opens "Blank cast refused" and starts voting
    And the voter presses Next
    Then Next should lead to a refusal "Your vote is invalid or blank"
    When the voter goes back to the ballot
    Then the voting screen should still be open with no cast button
    And the stored ballots should be    Blank cast allowed holds 1 ballot    Blank cast refused holds 0 ballots
    And the event should store exactly the ballots on the receipts


*** Keywords ***
A council event for one voter
    A synthetic election event with 1 eligible voters
    The event realm asks voters for a plain password
    A fresh browser session is opened for the voter

The voter signs in with every election open
    Each contest's instruction follows its selection limit
    The administrator imports the election event
    The effective configuration is recorded in the log
    The administrator prepares the event and opens online voting in every election
    The voter signs in to the voting portal

The blank-policies event
    [Documentation]    One election per blank vote policy. Nobody has to choose and unfilled seats
    ...                are allowed, so only the blank policy answers an empty contest.
    FOR    ${title}    ${policy}    IN    Blank allowed    allowed    Blank warned    warn
    ...    Blank noted    warn-only-in-review    Blank refused    not-allowed
        A council election "${title}" whose contest setting "presentation.blank_vote_policy" is ${policy}
    END
    Every contest setting "min_votes" is 0
    Every contest setting "presentation.under_vote_policy" is allowed
    Every contest setting "presentation.invalid_vote_policy" is allowed

The invalid-policies event
    [Documentation]    One election per invalid vote policy, each contest with an explicit invalid
    ...                option at the top. Over-votes are allowed with a message, so a second mark
    ...                in the one-seat contest is an implicit error that only the invalid policy
    ...                answers.
    FOR    ${title}    ${policy}    IN    Invalid allowed    allowed
    ...    Invalid exclusive    allowed-with-exclusive-explicit    Invalid warned    warn
    ...    Invalid alerted    warn-invalid-implicit-and-explicit    Invalid refused    not-allowed
    ...    Over-vote, invalid allowed    allowed    Over-vote, invalid warned    warn
        A council election "${title}" whose contest setting "presentation.invalid_vote_policy" is ${policy}
    END
    Every contest offers an explicit invalid option "Invalid vote"
    Every contest setting "max_votes" is 1
    Every contest setting "min_votes" is 0
    Every contest setting "presentation.blank_vote_policy" is allowed
    Every contest setting "presentation.under_vote_policy" is allowed
    Every contest setting "presentation.over_vote_policy" is allowed-with-msg

The rank-policies event
    [Documentation]    Instant-runoff contests. Each pair differs only in the policy under test; the
    ...                other rank policy warns, and the blank, invalid and over-vote policies never
    ...                block. Every scenario ranks Alice first, so no contest is read as empty.
    FOR    ${title}    ${policy}    IN    Ties warned    allowed-warn-and-dialog    Ties refused    not-allowed-warn-and-dialog
        A council election "${title}" whose contest setting "presentation.duplicated_rank_policy" is ${policy}
        In "${title}", the contest setting "presentation.preference_gaps_policy" is allowed-warn-and-dialog
    END
    FOR    ${title}    ${policy}    IN    Gaps warned    allowed-warn-and-dialog    Gaps refused    not-allowed-warn-and-dialog
        A council election "${title}" whose contest setting "presentation.preference_gaps_policy" is ${policy}
        In "${title}", the contest setting "presentation.duplicated_rank_policy" is allowed-warn-and-dialog
    END
    Every contest setting "counting_algorithm" is instant-runoff
    Every contest setting "voting_type" is preferential
    Every contest setting "max_votes" is 3
    Every contest setting "min_votes" is 0
    Every contest setting "presentation.under_vote_policy" is allowed
    Every contest setting "presentation.invalid_vote_policy" is allowed
    Every contest setting "presentation.blank_vote_policy" is allowed
    Every contest setting "presentation.over_vote_policy" is allowed-with-msg
