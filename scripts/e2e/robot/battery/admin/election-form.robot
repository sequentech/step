# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    An administrator edits the election's Data form in the release admin portal, in a
...              real browser: reaches it through the sidebar's event tree, chooses a value with the
...              form's own control, saves, leaves the form and opens it again, sees the value, then
...              publishes and the product's ballot style carries it.
Resource         admin-forms.resource
Test Teardown    Close the admin session and remove the event
Suite Teardown   The sign-in code step is back to its normal mode
Test Timeout     10 minutes
Test Tags        lane-browser    layer:admin-authoring    scope:election.presentation

*** Keywords ***
The administrator chooses the audit button placement in the form
    [Arguments]    ${start}    ${value}
    Given the election event is imported with election setting "presentation.audit_button_cfg" as "${start}"
    When the administrator opens the election data form
    And the administrator chooses "${value}" for "presentation.audit_button_cfg"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show "${value}" for "presentation.audit_button_cfg"
    And the stored election setting "presentation.audit_button_cfg" should be "${value}"
    When the administrator publishes the ballot
    Then the published ballot style setting "election_presentation.audit_button_cfg" should be "${value}"

The administrator switches the cast confirmation in the form
    [Arguments]    ${start}    ${state}    ${value}
    Given the election event is imported with election setting "presentation.cast_vote_confirm" as ${start}
    When the administrator opens the election data form
    And the administrator turns "presentation.cast_vote_confirm" ${state}
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the switch "presentation.cast_vote_confirm" should be ${state}
    And the stored election setting "presentation.cast_vote_confirm" should be ${value}
    When the administrator publishes the ballot
    Then the published ballot style setting "election_presentation.cast_vote_confirm" should be ${value}

*** Test Cases ***
The administrator turns on the cast confirmation in the election form
    [Tags]    pr
    [Template]    The administrator switches the cast confirmation in the form
    false    on    true

The administrator turns off the cast confirmation in the election form
    [Tags]    nightly
    [Template]    The administrator switches the cast confirmation in the form
    true    off    false

The administrator shows the audit button in the election form
    [Tags]    nightly
    [Template]    The administrator chooses the audit button placement in the form
    not-show    show

The administrator hides the audit button in the election form
    [Tags]    pr
    [Template]    The administrator chooses the audit button placement in the form
    show    not-show

The administrator moves the audit button into help in the election form
    [Tags]    nightly
    [Template]    The administrator chooses the audit button placement in the form
    show    show-in-help
