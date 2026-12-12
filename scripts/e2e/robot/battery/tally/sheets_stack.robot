# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Paper tally sheets as a clerk enters them and a supervisor reviews them.
...
...              Sheets are entered with `step-cli step tally-sheet create` and reviewed with
...              `step-cli step tally-sheet review` (harvest /create-new-tally-sheet and
...              /review-tally-sheet). What the product stored is read back from Hasura.
Resource         fixed_intention.resource
Library          TallyStack.py
Test Setup       An imported mayoral election with North and South side by side
Test Teardown    Remove the local fixture and CLI session
Test Timeout     15 minutes
Test Tags        lane-stack    scope:tally_sheet

*** Test Cases ***
The stored paper count keeps PENDING status, version 1, its channel, area, contest and content
    [Tags]    layer:service-behaviour
    When a clerk enters the South PAPER tally sheet for South counting    &{SOUTH PAPER COUNT}
    Then the stored South tally sheet has    status=PENDING    version=1    channel=PAPER    area=South
    ...    contest is the mayoral contest=True    reviewed=False    withdrawn=False    import=None
    And the stored South tally sheet content counts    &{SOUTH PAPER COUNT}

The stored POSTAL and IN_PERSON counts keep their channels and each start at version 1
    [Tags]    layer:service-behaviour
    When a clerk enters the postal POSTAL tally sheet for South counting    Alice=1    Bob=0    Carol=0
    And a clerk enters the in-person IN_PERSON tally sheet for South counting    Alice=0    Bob=0    Carol=1
    Then the stored postal tally sheet has    channel=POSTAL    version=1    status=PENDING
    And the stored in-person tally sheet has    channel=IN_PERSON    version=1    status=PENDING

The stored paper count keeps the supervisor's approval
    [Tags]    layer:service-behaviour
    Given a clerk enters the South PAPER tally sheet for South counting    &{SOUTH PAPER COUNT}
    When a supervisor approves the South tally sheet
    Then the stored South tally sheet has    status=APPROVED    reviewed=True    withdrawn=False

The stored paper count keeps the supervisor's disapproval
    [Tags]    layer:service-behaviour
    Given a clerk enters the South PAPER tally sheet for South counting    &{SOUTH PAPER COUNT}
    When a supervisor disapproves the South tally sheet
    Then the stored South tally sheet has    status=DISAPPROVED    reviewed=True

The stored corrected count keeps version 2 and the stored first count is withdrawn
    [Tags]    layer:service-behaviour
    Given a clerk enters the first PAPER tally sheet for South counting    &{SOUTH PAPER COUNT}
    And a supervisor approves the first tally sheet
    When a clerk enters the corrected PAPER tally sheet for South counting    Alice=1    Bob=0    Carol=0
    And a supervisor approves the corrected tally sheet
    Then the stored corrected tally sheet has    version=2    status=APPROVED    withdrawn=False
    And the stored first tally sheet has    version=1    withdrawn=True

The service refuses a second review of an approved paper count and the stored count stays approved
    [Tags]    expected-refusal    layer:expected-refusal
    Given a clerk enters the South PAPER tally sheet for South counting    &{SOUTH PAPER COUNT}
    And a supervisor approves the South tally sheet
    When a supervisor tries to approve the South tally sheet again
    Then step-cli should report "Failed to review tally sheet" from a refusal answered in plain text
    And the stored South tally sheet has    status=APPROVED    version=1    reviewed=True    withdrawn=False

The service refuses a paper count with more votes than its census and stores no count
    [Tags]    expected-refusal    layer:expected-refusal
    When a clerk tries to enter a PAPER tally sheet for South with 3 votes and a census of 2
    Then step-cli should report "Failed to create tally sheet" from a refusal answered in plain text
    And no tally sheet is stored for the event

*** Keywords ***
An imported mayoral election with North and South side by side
    A synthetic mayoral election counted by plurality-at-large
    The areas North and South stand side by side
    The administrator imports the election event
