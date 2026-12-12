# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation     The ballot meaning family on the stack: contests packed together.
...
...               One event holds an election for each row of the ballot meaning family that
...               uses packed encryption: one import, one key ceremony, one publication and
...               one tally for all 11 rows and for the over-vote pair, two more elections that
...               differ only in the Mayor contest's over-vote policy and so in the published
...               packed layout (expanded-capacity or legacy). Each election has one Mayor contest (A, B,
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
Suite Setup       The packed service rows are cast and counted
Suite Teardown    Archive the event and remove the local fixture
Test Template     The service row
Test Tags         lane-stack    family:ballot-meaning

*** Variables ***
&{ROW 01}    blank votes=allowed    invalid votes=allowed
...    whole blank ballots=disabled    decline=enabled
...    Ada=votes A
...    Bo=marks Mayor invalid
...    Cy=chooses the blank option
...    Di=declines
...    Ed=leaves Mayor empty
&{ROW 03}    blank votes=allowed    invalid votes=warn-invalid-implicit-and-explicit
...    whole blank ballots=enabled    decline=enabled
...    Ada=votes A
...    Bo=marks Mayor invalid
...    Cy=chooses the blank option
...    Di=declines
...    Ed=leaves Mayor empty, ballot marked wholly blank
&{ROW 04}    blank votes=allowed    invalid votes=not-allowed
...    whole blank ballots=disabled    decline=enabled
...    Ada=votes A
...    Bo=does not cast: the voting screen refuses the invalid mark
...    Cy=chooses the blank option
...    Di=declines
...    Ed=leaves Mayor empty
&{ROW 08}    blank votes=warn    invalid votes=warn-invalid-implicit-and-explicit
...    whole blank ballots=enabled    decline=enabled
...    Ada=votes A
...    Bo=marks Mayor invalid
...    Cy=chooses the blank option
...    Di=declines
...    Ed=leaves Mayor empty, ballot marked wholly blank
&{ROW 11}    blank votes=warn-only-in-review    invalid votes=allowed
...    whole blank ballots=disabled    decline=enabled
...    Ada=votes A
...    Bo=marks Mayor invalid
...    Cy=chooses the blank option
...    Di=declines
...    Ed=leaves Mayor empty
&{ROW 12}    blank votes=warn-only-in-review    invalid votes=warn
...    whole blank ballots=disabled    decline=disabled
...    Ada=votes A
...    Bo=marks Mayor invalid
...    Cy=chooses the blank option
...    Di=does not cast: the ballot offers no decline
...    Ed=leaves Mayor empty
&{ROW 13}    blank votes=warn-only-in-review    invalid votes=warn-invalid-implicit-and-explicit
...    whole blank ballots=disabled    decline=enabled
...    Ada=votes A
...    Bo=marks Mayor invalid
...    Cy=chooses the blank option
...    Di=declines
...    Ed=leaves Mayor empty
&{ROW 15}    blank votes=warn-only-in-review    invalid votes=allowed-with-exclusive-explicit
...    whole blank ballots=disabled    decline=disabled
...    Ada=votes A
...    Bo=marks Mayor invalid
...    Cy=chooses the blank option
...    Di=does not cast: the ballot offers no decline
...    Ed=leaves Mayor empty
&{ROW 16}    blank votes=not-allowed    invalid votes=allowed
...    whole blank ballots=enabled    decline=disabled
...    Ada=votes A
...    Bo=marks Mayor invalid
...    Cy=chooses the blank option
...    Di=does not cast: the ballot offers no decline
...    Ed=does not cast: the voting screen refuses an empty contest
&{ROW 19}    blank votes=not-allowed    invalid votes=not-allowed
...    whole blank ballots=disabled    decline=disabled
...    Ada=votes A
...    Bo=does not cast: the voting screen refuses the invalid mark
...    Cy=chooses the blank option
...    Di=does not cast: the ballot offers no decline
...    Ed=does not cast: the voting screen refuses an empty contest
&{ROW 20}    blank votes=not-allowed    invalid votes=allowed-with-exclusive-explicit
...    whole blank ballots=enabled    decline=enabled
...    Ada=votes A
...    Bo=marks Mayor invalid
...    Cy=chooses the blank option
...    Di=declines
...    Ed=does not cast: the voting screen refuses an empty contest
&{OVER-VOTES ALLOWED}    blank votes=allowed    invalid votes=allowed
...    whole blank ballots=disabled    decline=enabled
...    Mayor contest over_vote_policy=allowed
...    Ada=votes A
...    Bo=votes A and B
...    Cy=chooses the blank option
...    Di=declines
...    Ed=leaves Mayor empty
&{OVER-VOTES REFUSED}    blank votes=allowed    invalid votes=allowed
...    whole blank ballots=disabled    decline=enabled
...    Mayor contest over_vote_policy=not-allowed-with-msg-and-alert
...    Ada=votes A
...    Bo=does not cast: the packed encoder refuses votes for A and B
...    Cy=chooses the blank option
...    Di=declines
...    Ed=leaves Mayor empty


*** Test Cases ***
Packed Row 01: the published ballot carries blank votes allowed, invalid votes allowed, whole blank ballots disabled and decline enabled, and the tally counts its voters
    [Tags]    layer:import-persistence-publication-contract
    Row 01
    ...    Ada=votes A
    ...    Bo=marks Mayor invalid
    ...    Cy=chooses the blank option
    ...    Di=declines
    ...    Ed=leaves Mayor empty
    ...    valid=3    explicit blank=1    implicit blank=1    explicit invalid=1
    ...    A=1    B=0    Blank vote option=1    Invalid vote option=1
    ...    declined=1    whole blank ballots=not reported

Packed Row 03: the published ballot carries blank votes allowed, invalid votes warn-invalid-implicit-and-explicit, whole blank ballots enabled and decline enabled, and the tally counts its voters
    [Tags]    layer:import-persistence-publication-contract
    Row 03
    ...    Ada=votes A
    ...    Bo=marks Mayor invalid
    ...    Cy=chooses the blank option
    ...    Di=declines
    ...    Ed=leaves Mayor empty, ballot marked wholly blank
    ...    valid=3    explicit blank=1    implicit blank=1    explicit invalid=1
    ...    A=1    B=0    Blank vote option=1    Invalid vote option=1
    ...    declined=1    whole blank ballots=1

Packed Row 04: the published ballot carries blank votes allowed, invalid votes not-allowed, whole blank ballots disabled and decline enabled, and the tally counts its voters
    [Tags]    layer:import-persistence-publication-contract
    Row 04
    ...    Ada=votes A
    ...    Bo=does not cast: the voting screen refuses the invalid mark
    ...    Cy=chooses the blank option
    ...    Di=declines
    ...    Ed=leaves Mayor empty
    ...    valid=3    explicit blank=1    implicit blank=1    explicit invalid=0
    ...    A=1    B=0    Blank vote option=1    Invalid vote option=0
    ...    declined=1    whole blank ballots=not reported

Packed Row 08: the published ballot carries blank votes warn, invalid votes warn-invalid-implicit-and-explicit, whole blank ballots enabled and decline enabled, and the tally counts its voters
    [Tags]    layer:tally-behaviour
    Row 08
    ...    Ada=votes A
    ...    Bo=marks Mayor invalid
    ...    Cy=chooses the blank option
    ...    Di=declines
    ...    Ed=leaves Mayor empty, ballot marked wholly blank
    ...    valid=3    explicit blank=1    implicit blank=1    explicit invalid=1
    ...    A=1    B=0    Blank vote option=1    Invalid vote option=1
    ...    declined=1    whole blank ballots=1

Packed Row 11: the published ballot carries blank votes warn-only-in-review, invalid votes allowed, whole blank ballots disabled and decline enabled, and the tally counts its voters
    [Tags]    layer:import-persistence-publication-contract
    Row 11
    ...    Ada=votes A
    ...    Bo=marks Mayor invalid
    ...    Cy=chooses the blank option
    ...    Di=declines
    ...    Ed=leaves Mayor empty
    ...    valid=3    explicit blank=1    implicit blank=1    explicit invalid=1
    ...    A=1    B=0    Blank vote option=1    Invalid vote option=1
    ...    declined=1    whole blank ballots=not reported

Packed Row 12: the published ballot carries blank votes warn-only-in-review, invalid votes warn, whole blank ballots disabled and decline disabled, and the tally counts its voters
    [Tags]    layer:tally-behaviour
    Row 12
    ...    Ada=votes A
    ...    Bo=marks Mayor invalid
    ...    Cy=chooses the blank option
    ...    Di=does not cast: the ballot offers no decline
    ...    Ed=leaves Mayor empty
    ...    valid=3    explicit blank=1    implicit blank=1    explicit invalid=1
    ...    A=1    B=0    Blank vote option=1    Invalid vote option=1
    ...    declined=0    whole blank ballots=not reported

Packed Row 13: the published ballot carries blank votes warn-only-in-review, invalid votes warn-invalid-implicit-and-explicit, whole blank ballots disabled and decline enabled, and the tally counts its voters
    [Tags]    layer:tally-behaviour
    Row 13
    ...    Ada=votes A
    ...    Bo=marks Mayor invalid
    ...    Cy=chooses the blank option
    ...    Di=declines
    ...    Ed=leaves Mayor empty
    ...    valid=3    explicit blank=1    implicit blank=1    explicit invalid=1
    ...    A=1    B=0    Blank vote option=1    Invalid vote option=1
    ...    declined=1    whole blank ballots=not reported

Packed Row 15: the published ballot carries blank votes warn-only-in-review, invalid votes allowed-with-exclusive-explicit, whole blank ballots disabled and decline disabled, and the tally counts its voters
    [Tags]    layer:tally-behaviour
    Row 15
    ...    Ada=votes A
    ...    Bo=marks Mayor invalid
    ...    Cy=chooses the blank option
    ...    Di=does not cast: the ballot offers no decline
    ...    Ed=leaves Mayor empty
    ...    valid=3    explicit blank=1    implicit blank=1    explicit invalid=1
    ...    A=1    B=0    Blank vote option=1    Invalid vote option=1
    ...    declined=0    whole blank ballots=not reported

Packed Row 16: the published ballot carries blank votes not-allowed, invalid votes allowed, whole blank ballots enabled and decline disabled, and the tally counts its voters
    [Tags]    layer:tally-behaviour
    Row 16
    ...    Ada=votes A
    ...    Bo=marks Mayor invalid
    ...    Cy=chooses the blank option
    ...    Di=does not cast: the ballot offers no decline
    ...    Ed=does not cast: the voting screen refuses an empty contest
    ...    valid=2    explicit blank=1    implicit blank=0    explicit invalid=1
    ...    A=1    B=0    Blank vote option=1    Invalid vote option=1
    ...    declined=0    whole blank ballots=0

Packed Row 19: the published ballot carries blank votes not-allowed, invalid votes not-allowed, whole blank ballots disabled and decline disabled, and the tally counts its voters
    [Tags]    layer:import-persistence-publication-contract
    Row 19
    ...    Ada=votes A
    ...    Bo=does not cast: the voting screen refuses the invalid mark
    ...    Cy=chooses the blank option
    ...    Di=does not cast: the ballot offers no decline
    ...    Ed=does not cast: the voting screen refuses an empty contest
    ...    valid=2    explicit blank=1    implicit blank=0    explicit invalid=0
    ...    A=1    B=0    Blank vote option=1    Invalid vote option=0
    ...    declined=0    whole blank ballots=not reported

Packed Row 20: the published ballot carries blank votes not-allowed, invalid votes allowed-with-exclusive-explicit, whole blank ballots enabled and decline enabled, and the tally counts its voters
    [Tags]    layer:tally-behaviour
    Row 20
    ...    Ada=votes A
    ...    Bo=marks Mayor invalid
    ...    Cy=chooses the blank option
    ...    Di=declines
    ...    Ed=does not cast: the voting screen refuses an empty contest
    ...    valid=2    explicit blank=1    implicit blank=0    explicit invalid=1
    ...    A=1    B=0    Blank vote option=1    Invalid vote option=1
    ...    declined=1    whole blank ballots=0

Over-votes allowed: the expanded-capacity packed layout encodes Bo's votes for A and B and the tally counts them as one implicit invalid vote
    [Documentation]    Matched pair with "Over-votes refused": the same five voters and the
    ...    same settings except the Mayor contest's over-vote policy, which publishes the
    ...    expanded-capacity packed layout (a vote slot per candidate). The voting
    ...    portal's encoder then packs Bo's two choices, and the tally decodes them as an
    ...    over-vote (errors.implicit.selectedMax): an implicit invalid vote, not a vote for A or B.
    [Tags]    layer:tally-behaviour
    [Template]    NONE
    Then Over-votes allowed publishes the expanded-capacity packed layout
    And Over-votes allowed stored a ballot from each voter who casts
    ...    Ada=votes A    Bo=votes A and B    Cy=chooses the blank option
    ...    Di=declines    Ed=leaves Mayor empty
    And Over-votes allowed counts 3 valid (1 explicit and 1 implicit blank), 0 explicit and 1 implicit invalid
    And Over-votes allowed gives candidate totals
    ...    A=1    B=0    Blank vote=1    Invalid vote=0
    And Over-votes allowed records 1 declined and not reported whole blank ballots

Over-votes refused: the legacy packed layout has one vote slot, the encoder refuses Bo's votes for A and B and the tally counts the other voters
    [Documentation]    Matched pair with "Over-votes allowed": only the Mayor contest's
    ...    over-vote policy differs (not-allowed-with-msg-and-alert), which publishes the
    ...    legacy packed layout (max_votes = 1 vote slot). The voting portal's encoder,
    ...    run on the published ballot style, refuses Bo's two choices ("more elements
    ...    than the contest's vote slots (2 > 1)"), so no ballot of his is stored or counted.
    [Tags]    layer:tally-behaviour
    [Template]    NONE
    Then Over-votes refused publishes the legacy packed layout
    And the packed encoder refused Bo's votes for A and B in Over-votes refused
    And Over-votes refused stored a ballot from each voter who casts
    ...    Ada=votes A    Bo=does not cast: the packed encoder refuses votes for A and B
    ...    Cy=chooses the blank option    Di=declines    Ed=leaves Mayor empty
    And Over-votes refused counts 3 valid (1 explicit and 1 implicit blank), 0 explicit and 0 implicit invalid
    And Over-votes refused gives candidate totals
    ...    A=1    B=0    Blank vote=1    Invalid vote=0
    And Over-votes refused records 1 declined and not reported whole blank ballots

*** Keywords ***
The packed service rows are cast and counted
    Given one multiple-contests event holds an election for every row    Over-votes allowed=${OVER-VOTES ALLOWED}    Over-votes refused=${OVER-VOTES REFUSED}    Row 01=${ROW 01}    Row 03=${ROW 03}    Row 04=${ROW 04}    Row 08=${ROW 08}    Row 11=${ROW 11}    Row 12=${ROW 12}    Row 13=${ROW 13}    Row 15=${ROW 15}    Row 16=${ROW 16}    Row 19=${ROW 19}    Row 20=${ROW 20}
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
