# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    An online ballot cast while early voting is open and online voting has not started.
...              The product takes it as an early vote only in an area that allows early voting
...              (windmill insert_cast_vote.rs effective_voting_channel_for_status) and stores the
...              ballot on the EARLY_VOTING channel. OVCS (insert_cast_vote.rs:1343-1360, :1210, the
...              accepted ballot's voting_channel) counts it in the election statistics by channel
...              and needs an eligible area for an open early-voting channel, so a second area
...              offers early voting; release 10.1 keeps the channel in the cast vote's annotations
...              and opens the channel without that area.
Library          ../common/BatteryElection.py
Test Teardown    Remove the local fixture and CLI session
Test Tags        lane-stack    family:access    scope:area.presentation    field:allow_early_voting

*** Test Cases ***
An online ballot in an area allowing early voting is accepted as an early vote
    [Tags]    value:allow_early_voting    layer:service-behaviour
    Given an election whose area has early voting set to allow_early_voting
    When voter 1 tries to cast a ballot for Alice
    Then the ballot outcome should be accepted
    And voter 1 should have 1 stored ballot
    And the ballot box of the election should hold 1 ballot
    And every stored ballot of the election should be recorded on the EARLY_VOTING channel
    And the stored online voting status of the election should be NOT_STARTED

An online ballot in an area without early voting is refused while online voting has not started
    [Tags]    value:no_early_voting    layer:service-behaviour
    Given an election whose area has early voting set to no_early_voting
    When voter 1 tries to cast a ballot for Alice
    Then the ballot outcome should be refused, voting not started
    And voter 1 should have 0 stored ballots
    And the ballot box of the election should hold 0 ballots
    And the stored online voting status of the election should be NOT_STARTED

*** Keywords ***
An election whose area has early voting set to ${policy}
    Given a synthetic election event with 1 eligible voters
    And the event setting "voting_channels.early_voting" is true
    And the election setting "voting_channels.early_voting" is true
    And the election setting "presentation.initialization_report_policy" is not-required
    And the area setting "presentation.allow_early_voting" is ${policy}
    And a second area offers early voting to its own voters
    When the administrator imports the election event
    Then the stored election setting "voting_channels.early_voting" should be true
    And the stored area Council district setting "presentation.allow_early_voting" should be ${policy}
    When the trustees complete the automatic key ceremony
    And the administrator publishes the ballot
    And the administrator sets early voting of the election to OPEN
    Then the stored online voting status of the election should be NOT_STARTED
    When voter 1 signs in
