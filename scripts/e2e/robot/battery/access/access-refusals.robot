# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Status changes the release refuses because of an election setting.
Library          ../common/BatteryElection.py
Test Teardown    Remove the local fixture and CLI session
Test Tags        lane-stack    family:access    scope:election.presentation

*** Test Cases ***
Opening voting is refused while the required initialization report is missing
    [Tags]    layer:expected-refusal
    Given a synthetic election event with 1 eligible voters
    And the election setting "presentation.initialization_report_policy" is required
    And the administrator imports the election event
    When the administrator tries to set online voting of the election to OPEN
    Then the status change outcome should be refused
    And the stored online voting status of the election should be NOT_STARTED

Opening voting is accepted when no initialization report is required
    [Tags]    layer:service-behaviour
    Given a synthetic election event with 1 eligible voters
    And the election setting "presentation.initialization_report_policy" is not-required
    And the administrator imports the election event
    When the administrator tries to set online voting of the election to OPEN
    Then the status change outcome should be accepted
    And the stored online voting status of the election should be OPEN

Closing is refused and voting stays open when the voting period end is disallowed
    [Tags]    layer:expected-refusal
    Given a synthetic election event with 1 eligible voters
    And the election setting "presentation.voting_period_end" is disallowed
    And the administrator imports the election event
    And the administrator sets online voting of the election to OPEN
    When the administrator tries to set online voting of the election to CLOSED
    Then the status change outcome should be refused
    And the stored online voting status of the election should be OPEN

Closing is accepted when the voting period end is allowed
    [Tags]    layer:service-behaviour
    Given a synthetic election event with 1 eligible voters
    And the election setting "presentation.voting_period_end" is allowed
    And the administrator imports the election event
    And the administrator sets online voting of the election to OPEN
    When the administrator tries to set online voting of the election to CLOSED
    Then the status change outcome should be accepted
    And the stored online voting status of the election should be CLOSED
