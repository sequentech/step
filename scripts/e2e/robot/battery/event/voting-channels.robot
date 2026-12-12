# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    The channels an election offers decide which ballots it accepts. A voter signed in
...              to the voting portal votes through the online channel; the same voter and ballot are
...              accepted when the election offers online voting and refused when it does not. The
...              other channel flags are read back from the stored election: kiosk, telephone and
...              early voting need their own sign-in clients, and OVCS acts on no paper flag
...              (sequent-core election_config/validate.rs:138-147; tally sheets are entered by the
...              administrator).
Library          ../common/BatteryElection.py
Library          EventContracts.py
Test Teardown    Remove the local fixture and CLI session
Test Timeout     15 minutes
Test Tags        lane-stack    scope:voting_channels

*** Test Cases ***
An election that offers online voting accepts an online ballot
    [Tags]    service-behaviour    layer:service-behaviour
    Given a synthetic election event with 1 eligible voters
    And the election setting "voting_channels" is {"online": true, "kiosk": false, "telephone": false, "paper": false, "early_voting": false}
    When the administrator imports the election event
    And the administrator prepares the election and opens online voting
    And voter 1 tries to cast a ballot for Alice
    Then the ballot should be accepted
    And the ballot box of the election should hold 1 ballot

An election that does not offer online voting refuses an online ballot
    [Documentation]    Open this election directly as in A3. Opening the whole event would skip the
    ...                disabled channel and leave it NOT_STARTED. With voting OPEN, the refusal can
    ...                only come from the channel check. It carries its code as its whole message
    ...                (harvest/src/routes/insert_cast_vote.rs:214-218), unlike the status refusals,
    ...                whose messages describe the status (harvest/src/routes/insert_cast_vote.rs:209-213).
    [Tags]    service-behaviour    layer:service-behaviour    expected-refusal
    Given a synthetic election event with 1 eligible voters
    And the election setting "voting_channels" is {"online": false, "kiosk": false, "telephone": false, "paper": false, "early_voting": false}
    When the administrator imports the election event
    And the trustees complete the automatic key ceremony
    And the administrator publishes the ballot
    And the administrator sets online voting of the election to OPEN
    Then the stored online voting status of the election should be OPEN
    When voter 1 tries to cast a ballot for Alice
    Then the ballot should be refused with "CheckStatusFailed"
    And the refusal message should be exactly "CheckStatusFailed"
    And the ballot box of the election should hold 0 ballots

The stored election keeps its other channel flags on
    [Tags]    contract    layer:import-persistence-publication-contract
    [Documentation]    Configured event B (configured-events.json).
    Then in event B the stored election setting "voting_channels" should be {"online": true, "kiosk": true, "telephone": true, "paper": true, "early_voting": true}

The stored election keeps its other channel flags off
    [Tags]    contract    layer:import-persistence-publication-contract
    [Documentation]    Configured event C (configured-events.json).
    Then in event C the stored election setting "voting_channels" should be {"online": true, "kiosk": false, "telephone": false, "paper": false, "early_voting": false}
