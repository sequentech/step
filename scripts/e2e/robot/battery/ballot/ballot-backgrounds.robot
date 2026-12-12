# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation     Display settings do not change what a ballot means.
...
...               Every case publishes the town hall ballot with the base settings (blank and
...               invalid votes allowed, whole blank ballots and decline enabled, contests packed)
...               and one background of display-only settings: candidate order, the listed
...               order of Mayor's A and B, the audit button placement and the cast
...               confirmation. Their own effect on the voting portal is observed by the portal
...               battery (portal/evidence.json: PC-03, PC-04c, PC-08, PC-08a, PC-08b). Here
...               they must change nothing: each voter's ballot reads exactly as under the base
...               row of ballot-meaning.robot. Each case also requires the published style to
...               carry the background and to differ from the reference publication, so a
...               dropped write cannot pass.
...
...               A seed picks the backgrounds from the fixed list of combinations. Replay a run
...               with `--variable BACKGROUND_SEED:<seed>`; the seed is in the suite metadata,
...               in each case name and in its tags.
Library           BallotAudit.py
Library           BallotBackgrounds.py
Test Tags         lane-core    family:ballot-background    layer:core-library

*** Variables ***
${BACKGROUND_SEED}    1
&{BASE}           blank votes=allowed    invalid votes=allowed    whole blank ballots=enabled
...               decline=enabled    encryption=multiple-contests
&{Ada}            Mayor=A    Council=X
&{Bo}             Mayor=invalid    Council=Y
&{Cy}             Mayor=Blank vote    Council=X
&{Di}             decline=yes
&{Ed}             Mayor=${EMPTY}    Council=${EMPTY}

*** Test Cases ***
The reference background publishes as configured and keeps every voter's ballot meaning
    [Documentation]    The fixed reference against which every seeded background is compared.
    Given the town hall ballot is published with the reference background    ${BASE}
    Then every voter's ballot reads as under the base settings

Every background setting changed from the reference keeps every voter's ballot meaning
    [Documentation]    Candidate order alphabetical, B listed before A, audit button in help,
    ...    cast confirmation on: every background level that the reference does not use.
    Every voter's ballot means the same under the background
    ...    candidate order=alphabetical    Mayor listing=B first
    ...    audit button=show-in-help    cast confirmation=on

*** Keywords ***
Every voter's ballot means the same under the background
    [Arguments]    &{background}
    Given the town hall ballot is published under the background    ${BASE}    ${background}
    Then every voter's ballot reads as under the base settings

Every voter's ballot reads as under the base settings
    When Ada marks the ballot as intended    ${Ada}    yes
    Then the voting screen should say    continues
    And the ballot should be    accepted
    And the opened ballot should read    Mayor=A    Council=X    marks=none
    When Bo marks the ballot as intended    ${Bo}    yes
    Then the voting screen should say    continues
    And the ballot should be    accepted
    And the opened ballot should read    Mayor=Invalid vote + invalid mark    Council=Y    marks=none
    When Cy marks the ballot as intended    ${Cy}    yes
    Then the voting screen should say    continues
    And the ballot should be    accepted
    And the opened ballot should read    Mayor=Blank vote    Council=X    marks=none
    When Di marks the ballot as intended    ${Di}    yes
    Then the voting screen should say    not shown
    And the ballot should be    accepted
    And the opened ballot should read    Mayor=nothing    Council=nothing    marks=declined
    When Ed marks the ballot as intended    ${Ed}    yes
    Then the voting screen should say    continues
    And the ballot should be    accepted
    And the opened ballot should read    Mayor=nothing    Council=nothing    marks=whole blank
