# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    An event exported by a newer version can carry codes this release does not know.
...              For the number format and the platform branding the release reads such a code as no
...              policy rather than refusing the whole event; it keeps the code in the stored event
...              and publishes no policy. Configured event G in configured-events.json carries them.
...              Import, storage and publication contracts.
Library          ../common/BatteryElection.py
Library          EventContracts.py
Test Timeout     10 minutes
Test Tags        lane-stack    contract    layer:import-persistence-publication-contract

*** Test Cases ***
The stored event keeps an unknown number format and the published ballot carries none
    [Tags]    scope:event.presentation
    Then in event G the stored event setting "presentation.number_format_policy" should be "robot-dots"
    And in event G the published ballot style setting "election_event_presentation.number_format_policy" should be null

The stored event keeps an unknown platform branding code and the published ballot carries none
    [Tags]    scope:event.presentation
    Then in event G the stored event setting "presentation.platform_branding_policy" should be "robot-sideways"
    And in event G the published ballot style setting "election_event_presentation.platform_branding_policy" should be null

The stored event keeps a setting this release does not know and the published ballot leaves it out
    [Tags]    scope:event.presentation
    Then in event G the stored event setting "presentation.robot_setting_from_a_newer_version" should be {"enabled": true}
    And in event G the published ballot style has no "election_event_presentation.robot_setting_from_a_newer_version" setting

The published ballot keeps an unlisted invalid vote position as free text
    [Tags]    scope:candidate.presentation
    Then in event G the stored candidate Alice setting "presentation.invalid_vote_position" should be "middle"
    And in event G the published ballot style setting "contests.0.candidates[Alice].presentation.invalid_vote_position" should be "middle"
