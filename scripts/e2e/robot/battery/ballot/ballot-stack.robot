# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation     Ballots cast on the isolated stack and counted by the product's tally, under
...               the four corners of contest encryption and decline to vote.
...
...               Three synthetic voters keep the same intention in every case. Voter 1 votes
...               for Alice. Voter 2 leaves the contest empty. Voter 3 wants to decline, which
...               the voting portal offers only when decline is enabled and contests are packed
...               together (StartScreen.tsx:83-100). Where it is not offered, voter 3 casts
...               nothing. Blank votes are allowed, the contest takes 0 to 1 choices and whole
...               blank ballots stay disabled in every case. Ballots are cast unopened.
...               The two tracker cases need the OVCS ballot tracker policy (product:ovcs).
Library           BatteryElection
Library           BallotStack
Test Teardown     Remove the local fixture and CLI session
Test Tags         lane-stack    family:ballot-meaning    layer:tally-behaviour

*** Test Cases ***
Packed contests with decline enabled: the tally counts Alice 1 and one blank vote, and leaves the declined ballot out
    Given the town council ballot with encryption and decline    multiple-contests    enabled
    When the administrator prepares the election and opens online voting
    Then the published ballot style settings should be
    ...    election_event_presentation.contest_encryption_policy=multiple-contests
    ...    election_presentation.decline_to_vote_policy=enabled
    And voter 1 casts a ballot for Alice
    And voter 2 tries to cast a ballot for ${EMPTY}
    And the ballot should be accepted
    And voter 3 declines to vote in the election
    Then the ballot box of the election should hold 3 ballots
    When the administrator closes voting and completes the tally
    Then there should be 2 valid ballots, 1 blank ballots and 0 invalid ballots
    And the candidate totals should be    Alice=1    Bob=0    Carol=0

Packed contests with decline disabled: the tally counts Alice 1 and one blank vote
    Given the town council ballot with encryption and decline    multiple-contests    disabled
    When the administrator prepares the election and opens online voting
    Then the published ballot style settings should be
    ...    election_event_presentation.contest_encryption_policy=multiple-contests
    ...    election_presentation.decline_to_vote_policy=disabled
    And voter 1 casts a ballot for Alice
    And voter 2 tries to cast a ballot for ${EMPTY}
    And the ballot should be accepted
    Then the ballot box of the election should hold 2 ballots
    When the administrator closes voting and completes the tally
    Then there should be 2 valid ballots, 1 blank ballots and 0 invalid ballots
    And the candidate totals should be    Alice=1    Bob=0    Carol=0

Per-contest encryption with decline enabled: the tally counts Alice 1 and one blank vote
    Given the town council ballot with encryption and decline    single-contest    enabled
    When the administrator prepares the election and opens online voting
    Then the published ballot style settings should be
    ...    election_event_presentation.contest_encryption_policy=single-contest
    ...    election_presentation.decline_to_vote_policy=enabled
    And voter 1 casts a ballot for Alice
    And voter 2 tries to cast a ballot for ${EMPTY}
    And the ballot should be accepted
    Then the ballot box of the election should hold 2 ballots
    When the administrator closes voting and completes the tally
    Then there should be 2 valid ballots, 1 blank ballots and 0 invalid ballots
    And the candidate totals should be    Alice=1    Bob=0    Carol=0

Per-contest encryption with decline disabled: the tally counts Alice 1 and one blank vote
    Given the town council ballot with encryption and decline    single-contest    disabled
    When the administrator prepares the election and opens online voting
    Then the published ballot style settings should be
    ...    election_event_presentation.contest_encryption_policy=single-contest
    ...    election_presentation.decline_to_vote_policy=disabled
    And voter 1 casts a ballot for Alice
    And voter 2 tries to cast a ballot for ${EMPTY}
    And the ballot should be accepted
    Then the ballot box of the election should hold 2 ballots
    When the administrator closes voting and completes the tally
    Then there should be 2 valid ballots, 1 blank ballots and 0 invalid ballots
    And the candidate totals should be    Alice=1    Bob=0    Carol=0

A legacy tracker is accepted when the event explicitly allows old ballots
    [Tags]    product:ovcs    scope:event.presentation    -layer:tally-behaviour    layer:service-behaviour
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.contest_encryption_policy" is single-contest
    And the event setting "presentation.voter_signing_policy" is no-signature
    And the event setting "presentation.ballot_tracker_policy" is allow-legacy
    When the administrator imports the election event
    And the administrator prepares the election and opens online voting
    And voter 1 submits a ballot for Alice with a legacy tracker
    Then the ballot outcome should be accepted
    And voter 1 should have 1 stored ballot

A style-bound tracker policy rejects the old format but accepts a current ballot
    [Tags]    product:ovcs    scope:event.presentation    -layer:tally-behaviour    layer:service-behaviour
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.contest_encryption_policy" is single-contest
    And the event setting "presentation.voter_signing_policy" is no-signature
    And the event setting "presentation.ballot_tracker_policy" is style-bound
    When the administrator imports the election event
    And the administrator prepares the election and opens online voting
    And voter 1 submits a ballot for Alice with a legacy tracker
    # Harvest answers the tracker policy's refusal (windmill insert_cast_vote.rs
    # check_ballot_style_binding, BallotStyleMismatch) with this code alone.
    Then the ballot should be refused with "PokValidationFailed"
    And voter 1 should have 0 stored ballots
    When voter 1 casts a ballot for Alice
    Then voter 1 should have 1 stored ballot

*** Keywords ***
The town council ballot with encryption and decline
    [Arguments]    ${encryption}=multiple-contests    ${decline}=enabled
    A synthetic election event with 3 eligible voters
    Apply fixture settings
    ...    event.presentation.contest_encryption_policy=${encryption}
    ...    election.presentation.decline_to_vote_policy=${decline}
    ...    election.presentation.blank_ballots_policy=disabled
    ...    contest.presentation.blank_vote_policy=allowed
    ...    contest.min_votes=0
    The administrator imports the election event
    The stored event setting "presentation.contest_encryption_policy" should be ${encryption}
    The stored election setting "presentation.decline_to_vote_policy" should be ${decline}
    The stored contest settings should be
    ...    presentation.blank_vote_policy=allowed    min_votes=0
    The effective configuration is recorded in the log
