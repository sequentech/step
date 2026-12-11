# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    An administrator edits the contest's Data form in the release admin portal, in a
...              real browser: reaches it through the sidebar's event tree, chooses a value with the
...              form's own control, saves, leaves the form and opens it again, sees the value, then
...              publishes and the product's ballot style carries it.
Resource         admin-forms.resource
Test Teardown    Close the admin session and remove the event
Suite Teardown   The sign-in code step is back to its normal mode
Test Template    The administrator chooses a contest policy in the form
Test Timeout     10 minutes
Test Tags        lane-browser    layer:admin-authoring    scope:contest.presentation

*** Keywords ***
The administrator chooses a contest policy in the form
    [Arguments]    ${setting}    ${start}    ${value}
    Given the election event is imported with contest setting "presentation.${setting}" as "${start}"
    When the administrator opens the contest data form
    And the administrator chooses "${value}" for "presentation.${setting}"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show "${value}" for "presentation.${setting}"
    And the stored contest setting "presentation.${setting}" should be "${value}"
    When the administrator publishes the ballot
    Then the published ballot style setting "contests.0.presentation.${setting}" should be "${value}"

*** Test Cases ***                                                                     SETTING              START          VALUE
The administrator allows under-votes in the contest form
    [Tags]    pr
    under_vote_policy    warn    allowed
The administrator sets an under-vote warning in the contest form
    [Tags]    nightly
    under_vote_policy    allowed    warn
The administrator sets an under-vote warning only in review in the contest form
    [Tags]    nightly
    under_vote_policy    allowed    warn-only-in-review
The administrator sets an under-vote warning with an alert in the contest form
    [Tags]    nightly
    under_vote_policy    allowed    warn-and-alert
The administrator sets an under-vote warning with confirmation in review in the contest form
    [Tags]    nightly
    under_vote_policy    allowed    warn-and-confirm-in-review
The administrator sets random candidate order in the contest form
    [Tags]    nightly
    candidates_order    alphabetical    random
The administrator sets the custom candidate order in the contest form
    [Tags]    nightly
    candidates_order    random    custom
The administrator sets alphabetical candidate order in the contest form
    [Tags]    pr
    candidates_order    random    alphabetical
