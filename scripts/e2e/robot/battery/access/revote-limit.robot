# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    How many ballots one voter may cast in an election, from import to tally.
...              The limit is the election's "num_allowed_revotes": it counts every
...              accepted ballot, 0 means no limit, an absent limit allows one
...              ballot (OVCS windmill ballot_box.rs get_allowed_votes; release 10.1
...              the check_revote_limit trigger, COALESCE(num_allowed_revotes, 1)),
...              and only the voter's latest ballot is counted.
Library          ../common/BatteryElection.py
Test Teardown    Remove the local fixture and CLI session
Test Tags        lane-stack    scope:election    family:access

*** Test Cases ***
The import keeps the authored revote limit and the fixture's own cast confirmation
    [Tags]    scope:election.presentation    layer:import-persistence-publication-contract
    Given a synthetic election event with 1 eligible voters
    And the election setting "num_allowed_revotes" is 2
    When the administrator imports the election event
    Then the stored election setting "num_allowed_revotes" should be 2
    And the stored election setting "voting_channels.online" should be true
    And the stored election setting "voting_channels.kiosk" should be false
    And the stored election setting "presentation.grace_period_policy" should be "no-grace-period"
    And the stored election setting "presentation.cast_vote_confirm" should be true
    And the effective configuration is recorded in the log

The published ballot carries the revote limit the import stored and the grace period policy
    [Tags]    layer:import-persistence-publication-contract
    Given a synthetic election event with 1 eligible voters
    And the election setting "num_allowed_revotes" is 2
    And the administrator imports the election event
    And the stored election setting "num_allowed_revotes" should be 2
    When the trustees complete the automatic key ceremony
    And the administrator publishes the ballot
    Then the published ballot style setting "num_allowed_revotes" should be 2
    And the published ballot style setting "election_presentation.grace_period_policy" should be "no-grace-period"
    And the published ballot style setting "contests.0.max_votes" should be 1

A voter allowed two ballots replaces the first and is refused a third
    [Tags]    layer:service-behaviour
    Given a synthetic election event with 2 eligible voters
    And the election setting "num_allowed_revotes" is 2
    And the administrator imports the election event
    And the administrator prepares the election and opens online voting
    When voter 1 casts a ballot for Alice
    And voter 1 casts a ballot for Bob
    And voter 1 tries to cast a ballot for Carol
    Then the ballot should be refused with "InsertFailedExceedsAllowedRevotes"
    And voter 1 should have 2 stored ballots
    When the administrator closes voting and completes the tally
    Then there should be 1 valid ballots, 0 blank ballots and 0 invalid ballots
    And the candidate totals should be    Alice=0    Bob=1    Carol=0
    And the elected candidates in order should be    Bob

A voter whose election leaves out the revote limit may cast one ballot
    [Tags]    layer:service-behaviour
    Given a synthetic election event with 1 eligible voters
    And the fixture leaves out the election setting "num_allowed_revotes"
    And the administrator imports the election event
    And the stored election has no "num_allowed_revotes" setting
    And the administrator prepares the election and opens online voting
    When voter 1 casts a ballot for Alice
    And voter 1 tries to cast a ballot for Bob
    Then the ballot should be refused with "InsertFailedExceedsAllowedRevotes"
    And voter 1 should have 1 stored ballot
