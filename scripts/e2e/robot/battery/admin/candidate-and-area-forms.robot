# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    An administrator edits a candidate's Data form and an area's form in the release
...              admin portal, in a real browser: reaches it through the sidebar's event tree (the area
...              through the event's Areas tab), changes a value with the form's own control, saves,
...              leaves the form and opens it again, and sees the value. The candidate values are then published;
...              the release ballot style does not carry the area description, so that case ends with
...              the stored area.
Resource         admin-forms.resource
Test Teardown    Close the admin session and remove the event
Suite Teardown   The sign-in code step is back to its normal mode
Test Timeout     10 minutes
Test Tags        lane-browser    layer:admin-authoring

*** Test Cases ***
The administrator sets a candidate's type in the candidate form
    [Tags]    pr    scope:candidate
    Given the election event is imported with candidate Alice setting "type" as "robot-old-type"
    When the administrator opens the data form of candidate Alice
    And the administrator writes "robot-admin-type" in "type"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show "robot-admin-type" for "type"
    And the stored candidate Alice setting "type" should be "robot-admin-type"
    And a screenshot of the edited field named candidate-type-saved is saved
    When the administrator publishes the ballot
    Then the published ballot style setting "contests.0.candidates[Alice].candidate_type" should be "robot-admin-type"

The administrator marks a candidate as a category list in the candidate form
    [Tags]    nightly    scope:candidate.presentation
    Given the election event is imported with candidate Alice setting "presentation.is_category_list" as false
    When the administrator opens the data form of candidate Alice
    And the administrator turns "presentation.is_category_list" on
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the switch "presentation.is_category_list" should be on
    And the stored candidate Alice setting "presentation.is_category_list" should be true
    When the administrator publishes the ballot
    Then the published ballot style setting "contests.0.candidates[Alice].presentation.is_category_list" should be true

The administrator marks a candidate as not a category list in the candidate form
    [Tags]    nightly    scope:candidate.presentation
    Given the election event is imported with candidate Alice setting "presentation.is_category_list" as true
    When the administrator opens the data form of candidate Alice
    And the administrator turns "presentation.is_category_list" off
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the switch "presentation.is_category_list" should be off
    And the stored candidate Alice setting "presentation.is_category_list" should be false
    When the administrator publishes the ballot
    Then the published ballot style setting "contests.0.candidates[Alice].presentation.is_category_list" should be false

The administrator describes an area in the area form
    [Tags]    nightly    scope:area
    Given the election event is imported with area setting "description" as "Robot old area description"
    When the administrator opens the area form from the event's areas
    And the administrator writes "Robot admin area description" in "description"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show "Robot admin area description" for "description"
    And the stored area setting "description" should be "Robot admin area description"
