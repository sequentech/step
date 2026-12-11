# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    An administrator edits the election event's Data form in the release admin portal,
...              in a real browser: reaches it through the sidebar's event tree, chooses a value with
...              the form's own control, saves, leaves the form and opens it again, sees the value,
...              then publishes and the product's ballot style carries it. Each case starts from a different stored value, so the save is a change.
Resource         admin-forms.resource
Test Teardown    Close the admin session and remove the event
Suite Teardown   The sign-in code step is back to its normal mode
Test Timeout     10 minutes
Test Tags        lane-browser    layer:admin-authoring    scope:event.presentation

*** Keywords ***
The administrator chooses an event policy in the form
    [Arguments]    ${setting}    ${start}    ${value}
    Given the election event is imported with event setting "presentation.${setting}" as "${start}"
    When the administrator opens the event data form
    And the administrator chooses "${value}" for "presentation.${setting}"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show "${value}" for "presentation.${setting}"
    And the stored event setting "presentation.${setting}" should be "${value}"
    When the administrator publishes the ballot
    Then the published ballot style setting "election_event_presentation.${setting}" should be "${value}"

The administrator switches an event setting in the form
    [Arguments]    ${setting}    ${start}    ${state}    ${value}
    Given the election event is imported with event setting "presentation.${setting}" as ${start}
    When the administrator opens the event data form
    And the administrator turns "presentation.${setting}" ${state}
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the switch "presentation.${setting}" should be ${state}
    And the stored event setting "presentation.${setting}" should be ${value}
    When the administrator publishes the ballot
    Then the published ballot style setting "election_event_presentation.${setting}" should be ${value}

*** Test Cases ***
The administrator sets random election order in the event form
    [Tags]    pr
    [Template]    The administrator chooses an event policy in the form
    elections_order    alphabetical    random

The administrator sets the custom election order in the event form
    [Tags]    nightly
    [Template]    The administrator chooses an event policy in the form
    elections_order    random    custom

The administrator sets alphabetical election order in the event form
    [Tags]    nightly
    [Template]    The administrator chooses an event policy in the form
    elections_order    random    alphabetical

The administrator shows the cast vote log tab in the event form
    [Tags]    nightly
    [Template]    The administrator chooses an event policy in the form
    show_cast_vote_logs    hide-logs-tab    show-logs-tab

The administrator hides the cast vote log tab in the event form
    [Tags]    nightly
    [Template]    The administrator chooses an event policy in the form
    show_cast_vote_logs    show-logs-tab    hide-logs-tab

The administrator turns on skipping the election list in the event form
    [Tags]    nightly
    [Template]    The administrator switches an event setting in the form
    skip_election_list    false    on    true

The administrator turns off skipping the election list in the event form
    [Tags]    nightly
    [Template]    The administrator switches an event setting in the form
    skip_election_list    true    off    false

The administrator sets the logo address in the event form
    [Tags]    pr
    Given the election event is imported with event setting "presentation.logo_url" as "https://example.invalid/robot/old-logo.png"
    When the administrator opens the event data form
    And the administrator writes "https://example.invalid/robot/admin-logo.png" in "presentation.logo_url"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show "https://example.invalid/robot/admin-logo.png" for "presentation.logo_url"
    And a screenshot of the edited field named event-logo-saved is saved
    When the administrator publishes the ballot
    Then the published ballot style setting "election_event_presentation.logo_url" should be "https://example.invalid/robot/admin-logo.png"
