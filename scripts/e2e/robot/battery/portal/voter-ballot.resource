# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Open the OVCS voting portal's ballot for a freshly imported event as its
...              first synthetic voter. Author the event with BatteryElection's setting keywords
...              first (`A synthetic election event with 1 eligible voters`, then
...              `The ${owner} setting "${path}" is ${value}`), then call
...              `The ballot of the imported event is open for its voter`. Read the page with
...              `The ${role} elements should read`, `The page should show "${text}"` and
...              `The candidates should be listed as`; save it with `A screenshot named ${name} is saved`.
...              End the case with `Close the voter ballot`.
Library          ../common/BatteryElection.py
Library          PortalVoter.py
Library          instructions.py


*** Keywords ***
The ballot of the imported event is open for its voter
    The event realm asks voters for a plain password
    Each contest's instruction follows its selection limit
    The administrator imports the election event
    The effective configuration is recorded in the log
    The administrator prepares the election and opens online voting
    A fresh browser session is opened for the voter
    The voter opens the ballot

Close the voter ballot
    The browser session is closed
    Remove the local fixture and CLI session
