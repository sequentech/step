# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation     Ballots cast on the isolated stack and counted by the release tally, under
...               the four corners of contest encryption and decline to vote.
...
...               Three synthetic voters keep the same intention in every case. Voter 1 votes
...               for Alice. Voter 2 leaves the contest empty. Voter 3 wants to decline, which
...               the voting portal offers only when decline is enabled and contests are packed
...               together (StartScreen.tsx:99-108). Where it is not offered, voter 3 casts
...               nothing. Blank votes are allowed, the contest takes 0 to 1 choices and whole
...               blank ballots stay disabled in every case. Ballots are cast unopened.
Library           ../common/BatteryElection.py
Library           BallotStack.py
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
