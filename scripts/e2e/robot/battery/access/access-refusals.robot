# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Status changes the product refuses because of an election setting.
...              The ballot box seal cases need the event's Ballot Box Seal Policy, which only
...              OVCS has (release 10.1 has no ballot box seals).
Library          BatteryElection
Test Teardown    Remove the local fixture and CLI session
Test Tags        lane-stack    family:access    scope:election.presentation

*** Test Cases ***
Opening voting is refused while the required initialization report is missing
    [Tags]    layer:expected-refusal
    Given a synthetic election event with 1 eligible voters
    And the election setting "presentation.initialization_report_policy" is required
    And the administrator imports the election event
    When the administrator tries to set online voting of the election to OPEN
    Then the status change should be refused because "initialization report must be generated before opening the election"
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
    Then the status change should be refused because "has the voting period end disallowed"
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

Reopening closed voting is refused when the ballot boxes seal at close
    [Tags]    product:ovcs    layer:expected-refusal    scope:event.presentation
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.ballot_box_seal_policy" is seal-at-close
    And the administrator imports the election event
    And the stored event setting "presentation.ballot_box_seal_policy" should be "seal-at-close"
    And the administrator prepares the election and opens online voting
    And the administrator sets online voting of the election to CLOSED
    When the administrator tries to set online voting of the election to OPEN
    Then the status change outcome should be refused
    And the refusal should mention "Seal at close"
    And the stored online voting status of the election should be CLOSED

Reopening closed voting is accepted when the ballot boxes are not sealed
    [Tags]    product:ovcs    layer:service-behaviour    scope:event.presentation
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.ballot_box_seal_policy" is do-not-seal
    And the administrator imports the election event
    And the stored event setting "presentation.ballot_box_seal_policy" should be "do-not-seal"
    And the administrator prepares the election and opens online voting
    And the administrator sets online voting of the election to CLOSED
    When the administrator tries to set online voting of the election to OPEN
    Then the status change outcome should be accepted
    And the stored online voting status of the election should be OPEN

Voting that never started can be closed when the ballot boxes seal at close
    [Tags]    product:ovcs    layer:service-behaviour    scope:event.presentation
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.ballot_box_seal_policy" is seal-at-close
    And the administrator imports the election event
    And the trustees complete the automatic key ceremony
    And the administrator publishes the ballot
    When the administrator tries to set online voting of the election to CLOSED
    Then the status change outcome should be accepted
    And the stored online voting status of the election should be CLOSED

Voting that never started cannot be closed when the ballot boxes are not sealed
    [Tags]    product:ovcs    layer:expected-refusal    scope:event.presentation
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.ballot_box_seal_policy" is do-not-seal
    And the administrator imports the election event
    And the trustees complete the automatic key ceremony
    And the administrator publishes the ballot
    When the administrator tries to set online voting of the election to CLOSED
    Then the status change outcome should be refused
    And the refusal should mention "Unexpected next status"
    And the stored online voting status of the election should be NOT_STARTED
