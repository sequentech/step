# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    The election event record itself: identifiers, labels, audit links and the event's
...              list of voting channels, as the import stores them. None of these reach the ballot
...              style, so these are import and storage contracts read from the product database.
...              The election's own channels, which decide whether a ballot is accepted, are
...              exercised with real ballots in voting-channels.robot.
Library          ../common/BatteryElection.py
Library          EventContracts.py
Test Timeout     10 minutes
Test Tags        lane-stack    contract    layer:import-persistence-publication-contract

*** Test Cases ***
The stored event keeps its description
    [Tags]    scope:event
    Then in event A the stored event setting "description" should be "Synthetic contract event A"

The stored event has no description when none is imported
    [Tags]    scope:event
    Then in event B the stored event has no "description" setting

The stored event keeps its external identifier
    [Tags]    scope:event
    Then in event A the stored event setting "external_id" should be "robot-event-a"

The stored event has no external identifier when none is imported
    [Tags]    scope:event
    Then in event B the stored event has no "external_id" setting

The stored event keeps its labels
    [Tags]    scope:event
    Then in event A the stored event setting "labels" should be {"robot-label": "contract-a"}

The stored event has no labels when none are imported
    [Tags]    scope:event
    Then in event B the stored event has no "labels" setting

The stored and published event keeps its annotations as a whole
    [Documentation]    The annotation is stored and published unchanged in the data an IVR service would receive. Nothing reached or was used by a telephone system.
    [Tags]    scope:event
    Then in event A the stored event setting "annotations.ivr:phone-number" should be "+1 555 0100"
    And in event A the published ballot style setting "election_event_annotations.ivr:phone-number" should be "+1 555 0100"

The stored event keeps the encryption protocol name
    [Tags]    scope:event
    Then in event A the stored event setting "encryption_protocol" should be "RSA256"

The stored event keeps any encryption protocol name as written
    [Tags]    scope:event
    Then in event B the stored event setting "encryption_protocol" should be "robot-protocol-b"

The stored event keeps the audit mark
    [Tags]    scope:event
    Then in event A the stored event setting "is_audit" should be true

The stored event keeps the audit mark off
    [Tags]    scope:event
    Then in event B the stored event setting "is_audit" should be false

The stored event has no audit mark when none is imported
    [Tags]    scope:event
    Then in event C the stored event has no "is_audit" setting

The import drops an audit link that is not an event identifier
    [Tags]    scope:event
    Then in event A the stored event has no "audit_election_event_id" setting

The import moves an audit link to the event itself to its new identifier
    [Tags]    scope:event
    Then in event B the stored audit event should be the event itself

The stored event keeps its channel list as a whole
    [Tags]    scope:event
    Then in event A the stored event setting "voting_channels" should be {"online": true, "kiosk": false, "telephone": true, "paper": true, "early_voting": false}

The stored event keeps online voting on
    [Tags]    scope:voting_channels
    Then in event A the stored event setting "voting_channels.online" should be true

The stored event keeps online voting off
    [Tags]    scope:voting_channels
    Then in event C the stored event setting "voting_channels.online" should be false

The stored event keeps kiosk voting on
    [Tags]    scope:voting_channels
    Then in event B the stored event setting "voting_channels.kiosk" should be true

The stored event keeps kiosk voting off
    [Tags]    scope:voting_channels
    Then in event A the stored event setting "voting_channels.kiosk" should be false

The stored event keeps telephone voting on
    [Tags]    scope:voting_channels
    Then in event A the stored event setting "voting_channels.telephone" should be true

The stored event keeps telephone voting off
    [Tags]    scope:voting_channels
    Then in event B the stored event setting "voting_channels.telephone" should be false

The stored event keeps paper voting on
    [Tags]    scope:voting_channels
    Then in event A the stored event setting "voting_channels.paper" should be true

The stored event keeps paper voting off
    [Tags]    scope:voting_channels
    Then in event B the stored event setting "voting_channels.paper" should be false

The stored event keeps early voting on
    [Tags]    scope:voting_channels
    Then in event B the stored event setting "voting_channels.early_voting" should be true

The stored event keeps early voting off
    [Tags]    scope:voting_channels
    Then in event A the stored event setting "voting_channels.early_voting" should be false
