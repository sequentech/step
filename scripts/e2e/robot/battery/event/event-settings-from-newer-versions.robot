# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    An event exported by another version can carry settings the product does not declare.
...              The event presentation struct does not refuse unknown keys (sequent-core
...              src/ballot.rs:1339 on OVCS, ElectionEventPresentation), so the import keeps such a key
...              in the stored event and the published ballot style, which is built from the typed
...              struct, leaves it out. Release 10.1 also reads an unknown number format or platform
...              branding code as no policy rather than refusing the whole event; it keeps the code in
...              the stored event and publishes no policy (product:release-10.1 cases). Configured
...              event G in configured-events.json carries them.
...              Import, storage and publication contracts.
Library          ../common/BatteryElection.py
Library          EventContracts.py
Test Timeout     10 minutes
Test Tags        lane-stack    contract    layer:import-persistence-publication-contract

*** Test Cases ***
The stored event keeps an unknown number format and the published ballot carries none
    [Tags]    scope:event.presentation    product:release-10.1
    Then in event G the stored event setting "presentation.number_format_policy" should be "robot-dots"
    And in event G the published ballot style setting "election_event_presentation.number_format_policy" should be null

The stored event keeps an unknown platform branding code and the published ballot carries none
    [Tags]    scope:event.presentation    product:release-10.1
    Then in event G the stored event setting "presentation.platform_branding_policy" should be "robot-sideways"
    And in event G the published ballot style setting "election_event_presentation.platform_branding_policy" should be null

The stored event keeps a setting the product does not know and the published ballot leaves it out
    [Tags]    scope:event.presentation
    Then in event G the stored event setting "presentation.robot_setting_from_a_newer_version" should be {"enabled": true}
    And in event G the published ballot style has no "election_event_presentation.robot_setting_from_a_newer_version" setting

The published ballot keeps an unlisted invalid vote position as free text
    [Tags]    scope:candidate.presentation
    Then in event G the stored candidate Alice setting "presentation.invalid_vote_position" should be "middle"
    And in event G the published ballot style setting "contests.0.candidates[Alice].presentation.invalid_vote_position" should be "middle"
