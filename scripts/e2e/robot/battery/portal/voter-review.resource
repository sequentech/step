# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Steps shared by the voter portal review family. The five settings are always
...              written explicitly, both levels, so no row relies on a fixture default.
Library          ../common/BatteryElection.py
Library          PortalVoter.py
Library          instructions.py


*** Keywords ***
An event with one election and one council contest for Alice, Bob and Carol
    [Documentation]    One synthetic voter. Nobody has to choose: at least 0 selections. Each candidate
    ...                keeps a custom position (Carol 1st, Alice 2nd, Bob 3rd) that only counts when
    ...                the custom order is chosen; no candidate keeps its alphabetical place in it.
    A synthetic election event with 1 eligible voters
    The event realm asks voters for a plain password
    The contest setting "min_votes" is 0
    The contest setting "winning_candidates_num" is 1
    The candidate Carol setting "presentation.sort_order" is 0
    The candidate Alice setting "presentation.sort_order" is 1
    The candidate Bob setting "presentation.sort_order" is 2
    A fresh browser session is opened for the voter

The council contest allows at most ${count} selections
    The contest setting "max_votes" is ${count}

The council contest asks to confirm unfilled positions in review
    The contest setting "presentation.under_vote_policy" is warn-and-confirm-in-review

The council contest allows unfilled positions without asking
    The contest setting "presentation.under_vote_policy" is allowed

The election asks for confirmation before casting
    The election setting "presentation.cast_vote_confirm" is true

The election casts without a confirmation question
    The election setting "presentation.cast_vote_confirm" is false

The audit button is shown inside the ballot ID help
    The election setting "presentation.audit_button_cfg" is show-in-help

The audit button is shown beside the cast button
    The election setting "presentation.audit_button_cfg" is show

Candidates are listed alphabetically
    The contest setting "presentation.candidates_order" is alphabetical

Candidates are listed in the custom order
    The contest setting "presentation.candidates_order" is custom

The administrator imports the event, prepares it and opens online voting
    Each contest's instruction follows its selection limit
    The administrator imports the election event
    The effective configuration is recorded in the log
    The administrator prepares the election and opens online voting

The published ballot should carry
    [Arguments]    ${max}    ${unfilled}    ${confirm}    ${audit}    ${order}
    [Documentation]    Read back from the ballot style the voter receives, which is where the
    ...                review screen reads all five settings.
    The published ballot style settings should be
    ...    contests.0.max_votes=${max}
    ...    contests.0.min_votes=0
    ...    contests.0.presentation.under_vote_policy=${unfilled}
    ...    election_presentation.cast_vote_confirm=${confirm}
    ...    election_presentation.audit_button_cfg=${audit}
    ...    contests.0.presentation.candidates_order=${order}
    ...    contests.0.candidates[Carol].presentation.sort_order=0
    ...    contests.0.candidates[Alice].presentation.sort_order=1
    ...    contests.0.candidates[Bob].presentation.sort_order=2

The voter challenges one ballot for Alice and it opens correctly
    [Arguments]    ${screenshot}=${EMPTY}
    [Documentation]    Observations O5 to O8: the challenged ballot is opened with the product's
    ...                sequent-core code outside the portal session.
    The voter challenges the ballot and downloads it
    The downloaded ballot should open correctly against the published election key
    Its plaintext should select only Alice, ranked first, with no blank, invalid or declined flag
    Its ballot ID should be the one the review screen displayed
    IF    $screenshot    A screenshot named ${screenshot} is saved
    A copy with an altered opening should fail verification
    No ballot should be stored for the voter

The voter starts again and reviews Alice alone
    The voter starts again
    The voter selects only Alice and continues to review
    No warning should appear before the review
    The review should show only Alice

The fresh ballot is stored once and counted for Alice
    [Arguments]    ${screenshot}=${EMPTY}
    [Documentation]    Observations O10 and O11. The cast ballot is never opened: the tally counts it.
    The receipt should show a ballot ID
    Exactly one ballot should be stored: the fresh one on the receipt
    IF    $screenshot    A screenshot named ${screenshot} is saved
    The administrator closes voting and completes the tally
    There should be 1 valid ballots, 0 blank ballots and 0 invalid ballots
    The candidate totals should be    Alice=1    Bob=0    Carol=0

Close the voter session and the fixture
    The browser session is closed
    Remove the local fixture and CLI session
