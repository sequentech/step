# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Values of the review family's settings that the release refuses to publish.
...              The publication function (create_ballot_style) rejects each unknown value and
...              names it; no ballot style is produced.
Library          ReviewRules.py
Suite Teardown   Remove the private rule files
Test Tags        lane-core    family:portal-review    expected-refusal    layer:expected-refusal


*** Test Cases ***
An unknown unfilled-positions policy is refused at publication
    [Tags]    scope:contest.presentation
    When the release publishes the council contest with    2    warn-sometimes    true    show    alphabetical
    Then publishing should be refused, naming "unknown variant `warn-sometimes`"

An unknown candidate order is refused at publication
    [Tags]    scope:contest.presentation
    When the release publishes the council contest with    2    allowed    true    show    by-party
    Then publishing should be refused, naming "unknown variant `by-party`"

An unknown audit button placement is refused at publication
    [Tags]    scope:election.presentation
    When the release publishes the council contest with    2    allowed    true    hidden    alphabetical
    Then publishing should be refused, naming "unknown variant `hidden`"

A cast confirmation that is not true or false is refused at publication
    [Tags]    scope:election.presentation
    When the release publishes the council contest with    2    allowed    "yes"    show    alphabetical
    Then publishing should be refused, naming "expected a boolean"
