# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Shared steps of the admin form suites: one imported election event per case,
...              one administrator browser session, and cleanup of both.
Library          ../common/BatteryElection.py
Library          AdminPortal.py

*** Keywords ***
The election event is imported with ${owner} setting "${setting}" as ${start}
    Given a synthetic election event with 1 eligible voters
    And the ${owner} setting "${setting}" is ${start}
    When the administrator imports the election event
    And the administrator signs in to the admin portal

Close the admin session and remove the event
    Run Keyword And Ignore Error    the admin browser session is closed
    remove the local fixture and CLI session
