# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation     The ballot meaning family on the stack: one ciphertext per contest.
...
...               One event holds an election for each row of the ballot meaning family that
...               uses per-contest encryption: one import, one key ceremony, one publication and
...               one tally for all 9 rows. Each election has one Mayor contest (A, B,
...               an explicit "Blank vote" option and an explicit "Invalid vote" option, 0 to 1
...               choice). Each row says in words what each of the five voters does. A voter
...               "does not cast" where the published ballot offers no such choice or where
...               the voting screen would refuse it; ballots are cast unopened.
...
...               These rows cast ONLY the intentions listed and check what the service stored and
...               counted. They do not show that a prohibited intention is blocked: that is shown
...               in the real voter UI, where the voter is stopped and no ballot is stored
...               (portal/ballot-behaviour.robot: "BB1 Each blank vote policy answers an empty
...               contest in its own way", "BB2 Each invalid vote policy answers the explicit
...               invalid option in its own way", "BB3 Packed contests: whole blank ballots and
...               the decline control follow the election").
...
...               Expected counts are literal per row: valid ballots, explicit and implicit blank
...               votes, explicit invalid votes, the totals of A, B, the blank option and the
...               invalid option, declined ballots and the election's whole blank ballot count.
Library           BallotService.py
Suite Setup       The per-contest service rows are cast and counted
Suite Teardown    Archive the event and remove the local fixture
Test Template     The service row
Test Tags         lane-stack    family:ballot-meaning

*** Variables ***
&{ROW 02}    blank votes=allowed    invalid votes=warn
...    whole blank ballots=disabled    decline=disabled
...    Ada=votes A
...    Bo=marks Mayor invalid
...    Cy=chooses the blank option
...    Di=does not cast: the ballot offers no decline
...    Ed=leaves Mayor empty
&{ROW 05}    blank votes=allowed    invalid votes=allowed-with-exclusive-explicit
...    whole blank ballots=disabled    decline=enabled
...    Ada=votes A
...    Bo=marks Mayor invalid
...    Cy=chooses the blank option
...    Di=does not cast: the ballot offers no decline
...    Ed=leaves Mayor empty
&{ROW 06}    blank votes=warn    invalid votes=allowed
...    whole blank ballots=disabled    decline=enabled
...    Ada=votes A
...    Bo=marks Mayor invalid
...    Cy=chooses the blank option
...    Di=does not cast: the ballot offers no decline
...    Ed=leaves Mayor empty
&{ROW 07}    blank votes=warn    invalid votes=warn
...    whole blank ballots=enabled    decline=enabled
...    Ada=votes A
...    Bo=marks Mayor invalid
...    Cy=chooses the blank option
...    Di=does not cast: the ballot offers no decline
...    Ed=leaves Mayor empty
&{ROW 09}    blank votes=warn    invalid votes=not-allowed
...    whole blank ballots=enabled    decline=disabled
...    Ada=votes A
...    Bo=does not cast: the voting screen refuses the invalid mark
...    Cy=chooses the blank option
...    Di=does not cast: the ballot offers no decline
...    Ed=leaves Mayor empty
&{ROW 10}    blank votes=warn    invalid votes=allowed-with-exclusive-explicit
...    whole blank ballots=enabled    decline=disabled
...    Ada=votes A
...    Bo=marks Mayor invalid
...    Cy=chooses the blank option
...    Di=does not cast: the ballot offers no decline
...    Ed=leaves Mayor empty
&{ROW 14}    blank votes=warn-only-in-review    invalid votes=not-allowed
...    whole blank ballots=enabled    decline=disabled
...    Ada=votes A
...    Bo=does not cast: the voting screen refuses the invalid mark
...    Cy=chooses the blank option
...    Di=does not cast: the ballot offers no decline
...    Ed=leaves Mayor empty
&{ROW 17}    blank votes=not-allowed    invalid votes=warn
...    whole blank ballots=enabled    decline=disabled
...    Ada=votes A
...    Bo=marks Mayor invalid
...    Cy=chooses the blank option
...    Di=does not cast: the ballot offers no decline
...    Ed=does not cast: the voting screen refuses an empty contest
&{ROW 18}    blank votes=not-allowed    invalid votes=warn-invalid-implicit-and-explicit
...    whole blank ballots=disabled    decline=disabled
...    Ada=votes A
...    Bo=marks Mayor invalid
...    Cy=chooses the blank option
...    Di=does not cast: the ballot offers no decline
...    Ed=does not cast: the voting screen refuses an empty contest

*** Test Cases ***
Per-contest Row 02: the published ballot carries blank votes allowed, invalid votes warn, whole blank ballots disabled and decline disabled, and the tally counts its voters
    [Tags]    layer:import-persistence-publication-contract
    Row 02
    ...    Ada=votes A
    ...    Bo=marks Mayor invalid
    ...    Cy=chooses the blank option
    ...    Di=does not cast: the ballot offers no decline
    ...    Ed=leaves Mayor empty
    ...    valid=3    explicit blank=1    implicit blank=1    explicit invalid=1
    ...    A=1    B=0    Blank vote option=1    Invalid vote option=1
    ...    declined=0    whole blank ballots=not reported

Per-contest Row 05: the published ballot carries blank votes allowed, invalid votes allowed-with-exclusive-explicit, whole blank ballots disabled and decline enabled, and the tally counts its voters
    [Tags]    layer:import-persistence-publication-contract
    Row 05
    ...    Ada=votes A
    ...    Bo=marks Mayor invalid
    ...    Cy=chooses the blank option
    ...    Di=does not cast: the ballot offers no decline
    ...    Ed=leaves Mayor empty
    ...    valid=3    explicit blank=1    implicit blank=1    explicit invalid=1
    ...    A=1    B=0    Blank vote option=1    Invalid vote option=1
    ...    declined=0    whole blank ballots=not reported

Per-contest Row 06: the published ballot carries blank votes warn, invalid votes allowed, whole blank ballots disabled and decline enabled, and the tally counts its voters
    [Tags]    layer:import-persistence-publication-contract
    Row 06
    ...    Ada=votes A
    ...    Bo=marks Mayor invalid
    ...    Cy=chooses the blank option
    ...    Di=does not cast: the ballot offers no decline
    ...    Ed=leaves Mayor empty
    ...    valid=3    explicit blank=1    implicit blank=1    explicit invalid=1
    ...    A=1    B=0    Blank vote option=1    Invalid vote option=1
    ...    declined=0    whole blank ballots=not reported

Per-contest Row 07: the published ballot carries blank votes warn, invalid votes warn, whole blank ballots enabled and decline enabled, and the tally counts its voters
    [Tags]    layer:tally-behaviour
    Row 07
    ...    Ada=votes A
    ...    Bo=marks Mayor invalid
    ...    Cy=chooses the blank option
    ...    Di=does not cast: the ballot offers no decline
    ...    Ed=leaves Mayor empty
    ...    valid=3    explicit blank=1    implicit blank=1    explicit invalid=1
    ...    A=1    B=0    Blank vote option=1    Invalid vote option=1
    ...    declined=0    whole blank ballots=not reported

Per-contest Row 09: the published ballot carries blank votes warn, invalid votes not-allowed, whole blank ballots enabled and decline disabled, and the tally counts its voters
    [Tags]    layer:tally-behaviour
    Row 09
    ...    Ada=votes A
    ...    Bo=does not cast: the voting screen refuses the invalid mark
    ...    Cy=chooses the blank option
    ...    Di=does not cast: the ballot offers no decline
    ...    Ed=leaves Mayor empty
    ...    valid=3    explicit blank=1    implicit blank=1    explicit invalid=0
    ...    A=1    B=0    Blank vote option=1    Invalid vote option=0
    ...    declined=0    whole blank ballots=not reported

Per-contest Row 10: the published ballot carries blank votes warn, invalid votes allowed-with-exclusive-explicit, whole blank ballots enabled and decline disabled, and the tally counts its voters
    [Tags]    layer:tally-behaviour
    Row 10
    ...    Ada=votes A
    ...    Bo=marks Mayor invalid
    ...    Cy=chooses the blank option
    ...    Di=does not cast: the ballot offers no decline
    ...    Ed=leaves Mayor empty
    ...    valid=3    explicit blank=1    implicit blank=1    explicit invalid=1
    ...    A=1    B=0    Blank vote option=1    Invalid vote option=1
    ...    declined=0    whole blank ballots=not reported

Per-contest Row 14: the published ballot carries blank votes warn-only-in-review, invalid votes not-allowed, whole blank ballots enabled and decline disabled, and the tally counts its voters
    [Tags]    layer:tally-behaviour
    Row 14
    ...    Ada=votes A
    ...    Bo=does not cast: the voting screen refuses the invalid mark
    ...    Cy=chooses the blank option
    ...    Di=does not cast: the ballot offers no decline
    ...    Ed=leaves Mayor empty
    ...    valid=3    explicit blank=1    implicit blank=1    explicit invalid=0
    ...    A=1    B=0    Blank vote option=1    Invalid vote option=0
    ...    declined=0    whole blank ballots=not reported

Per-contest Row 17: the published ballot carries blank votes not-allowed, invalid votes warn, whole blank ballots enabled and decline disabled, and the tally counts its voters
    [Tags]    layer:tally-behaviour
    Row 17
    ...    Ada=votes A
    ...    Bo=marks Mayor invalid
    ...    Cy=chooses the blank option
    ...    Di=does not cast: the ballot offers no decline
    ...    Ed=does not cast: the voting screen refuses an empty contest
    ...    valid=2    explicit blank=1    implicit blank=0    explicit invalid=1
    ...    A=1    B=0    Blank vote option=1    Invalid vote option=1
    ...    declined=0    whole blank ballots=not reported

Per-contest Row 18: the published ballot carries blank votes not-allowed, invalid votes warn-invalid-implicit-and-explicit, whole blank ballots disabled and decline disabled, and the tally counts its voters
    [Tags]    layer:tally-behaviour
    Row 18
    ...    Ada=votes A
    ...    Bo=marks Mayor invalid
    ...    Cy=chooses the blank option
    ...    Di=does not cast: the ballot offers no decline
    ...    Ed=does not cast: the voting screen refuses an empty contest
    ...    valid=2    explicit blank=1    implicit blank=0    explicit invalid=1
    ...    A=1    B=0    Blank vote option=1    Invalid vote option=1
    ...    declined=0    whole blank ballots=not reported

*** Keywords ***
The per-contest service rows are cast and counted
    Given one single-contest event holds an election for every row    Row 02=${ROW 02}    Row 05=${ROW 05}    Row 06=${ROW 06}    Row 07=${ROW 07}    Row 09=${ROW 09}    Row 10=${ROW 10}    Row 14=${ROW 14}    Row 17=${ROW 17}    Row 18=${ROW 18}
    When the administrator imports it, completes the key ceremony and publishes every ballot
    And the fixed voters cast as each row says
    And the administrator closes voting and completes one tally

The service row
    [Arguments]    ${row}    ${Ada}    ${Bo}    ${Cy}    ${Di}    ${Ed}
    ...    ${valid}    ${explicit blank}    ${implicit blank}    ${explicit invalid}
    ...    ${A}    ${B}    ${Blank vote option}    ${Invalid vote option}
    ...    ${declined}    ${whole blank ballots}
    Then ${row} publishes the ballot it was configured with
    And ${row} stored a ballot from each voter who casts
    ...    Ada=${Ada}    Bo=${Bo}    Cy=${Cy}    Di=${Di}    Ed=${Ed}
    And ${row} counts ${valid} valid (${explicit blank} explicit and ${implicit blank} implicit blank) and ${explicit invalid} explicit invalid
    And ${row} gives candidate totals
    ...    A=${A}    B=${B}    Blank vote=${Blank vote option}    Invalid vote=${Invalid vote option}
    And ${row} records ${declined} declined and ${whole blank ballots} whole blank ballots
