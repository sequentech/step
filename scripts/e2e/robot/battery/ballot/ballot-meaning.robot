# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation     Five voters mark the same ballot under different ballot settings.
...
...               The town hall election has two contests, Mayor (A, B, a blank option and an
...               invalid mark) and Council (X, Y), each with at most one choice and none required.
...               Five settings vary: the blank vote policy of both contests, Mayor's invalid vote
...               policy, the election's whole-blank-ballot and decline-to-vote policies, and the
...               event's encryption layout (each contest separately, or all contests packed).
...
...               Each case builds the ballot style with sequent-core's create_ballot_style, the
...               function windmill's publication calls (with a fresh real key and the fixture
...               election's key ceremony, no dates), then reads the settings back from it. The voter's selection goes through the
...               voting screen rules, the product's encoder and ElGamal encryption under a fresh
...               key. The challenge ballot is verified against its opening, decrypted with the
...               trustee key and decoded. A copy with a changed opening must fail verification.
...
...               Columns: what the voting screen does when the voter presses Next, whether the
...               ballot is encrypted, what Mayor and Council decode to (selections, explicit
...               invalid mark, policy errors and alerts) and the whole-ballot marks. A dash means
...               the voter never got that far.
...
...               Di's decline is a row only where the voting portal offers a decline control: decline
...               enabled with the packed layout. Ed's empty ballot carries the whole-ballot blank mark
...               only where the portal sets it: whole blank ballots enabled with the packed layout.
Library           BallotAudit.py
Test Template     A voter's ballot under the row
Test Tags         lane-core    family:ballot-meaning    layer:core-library

*** Keywords ***
A voter's ballot under the row
    [Arguments]    ${row}    ${voter}    ${screen}    ${ballot}    ${mayor}    ${council}    ${marks}
    Given the town hall ballot is published with    &{row}
    When ${voter} marks the ballot as intended    ${${voter}}    ${row}[portal marks an empty ballot wholly blank]
    Then the voting screen should say    ${screen}
    And the ballot should be    ${ballot}
    And the opened ballot should read    Mayor=${mayor}    Council=${council}    marks=${marks}

*** Variables ***
# The fixed voter intentions, the same in every row.
&{Ada}    Mayor=A    Council=X
&{Bo}     Mayor=invalid    Council=Y
&{Cy}     Mayor=Blank vote    Council=X
&{Di}     decline=yes
&{Ed}     Mayor=${EMPTY}    Council=${EMPTY}

&{ROW 01}    blank votes=allowed    invalid votes=allowed    whole blank ballots=disabled    decline=enabled    encryption=multiple-contests    portal marks an empty ballot wholly blank=no
&{ROW 02}    blank votes=allowed    invalid votes=warn    whole blank ballots=disabled    decline=disabled    encryption=single-contest    portal marks an empty ballot wholly blank=no
&{ROW 03}    blank votes=allowed    invalid votes=warn-invalid-implicit-and-explicit    whole blank ballots=enabled    decline=enabled    encryption=multiple-contests    portal marks an empty ballot wholly blank=yes
&{ROW 04}    blank votes=allowed    invalid votes=not-allowed    whole blank ballots=disabled    decline=enabled    encryption=multiple-contests    portal marks an empty ballot wholly blank=no
&{ROW 05}    blank votes=allowed    invalid votes=allowed-with-exclusive-explicit    whole blank ballots=disabled    decline=enabled    encryption=single-contest    portal marks an empty ballot wholly blank=no
&{ROW 06}    blank votes=warn    invalid votes=allowed    whole blank ballots=disabled    decline=enabled    encryption=single-contest    portal marks an empty ballot wholly blank=no
&{ROW 07}    blank votes=warn    invalid votes=warn    whole blank ballots=enabled    decline=enabled    encryption=single-contest    portal marks an empty ballot wholly blank=no
&{ROW 08}    blank votes=warn    invalid votes=warn-invalid-implicit-and-explicit    whole blank ballots=enabled    decline=enabled    encryption=multiple-contests    portal marks an empty ballot wholly blank=yes
&{ROW 09}    blank votes=warn    invalid votes=not-allowed    whole blank ballots=enabled    decline=disabled    encryption=single-contest    portal marks an empty ballot wholly blank=no
&{ROW 10}    blank votes=warn    invalid votes=allowed-with-exclusive-explicit    whole blank ballots=enabled    decline=disabled    encryption=single-contest    portal marks an empty ballot wholly blank=no
&{ROW 11}    blank votes=warn-only-in-review    invalid votes=allowed    whole blank ballots=disabled    decline=enabled    encryption=multiple-contests    portal marks an empty ballot wholly blank=no
&{ROW 12}    blank votes=warn-only-in-review    invalid votes=warn    whole blank ballots=disabled    decline=disabled    encryption=multiple-contests    portal marks an empty ballot wholly blank=no
&{ROW 13}    blank votes=warn-only-in-review    invalid votes=warn-invalid-implicit-and-explicit    whole blank ballots=disabled    decline=enabled    encryption=multiple-contests    portal marks an empty ballot wholly blank=no
&{ROW 14}    blank votes=warn-only-in-review    invalid votes=not-allowed    whole blank ballots=enabled    decline=disabled    encryption=single-contest    portal marks an empty ballot wholly blank=no
&{ROW 15}    blank votes=warn-only-in-review    invalid votes=allowed-with-exclusive-explicit    whole blank ballots=disabled    decline=disabled    encryption=multiple-contests    portal marks an empty ballot wholly blank=no
&{ROW 16}    blank votes=not-allowed    invalid votes=allowed    whole blank ballots=enabled    decline=disabled    encryption=multiple-contests    portal marks an empty ballot wholly blank=yes
&{ROW 17}    blank votes=not-allowed    invalid votes=warn    whole blank ballots=enabled    decline=disabled    encryption=single-contest    portal marks an empty ballot wholly blank=no
&{ROW 18}    blank votes=not-allowed    invalid votes=warn-invalid-implicit-and-explicit    whole blank ballots=disabled    decline=disabled    encryption=single-contest    portal marks an empty ballot wholly blank=no
&{ROW 19}    blank votes=not-allowed    invalid votes=not-allowed    whole blank ballots=disabled    decline=disabled    encryption=multiple-contests    portal marks an empty ballot wholly blank=no
&{ROW 20}    blank votes=not-allowed    invalid votes=allowed-with-exclusive-explicit    whole blank ballots=enabled    decline=enabled    encryption=multiple-contests    portal marks an empty ballot wholly blank=yes
&{CONTROL BASE}    blank votes=allowed    invalid votes=allowed    whole blank ballots=enabled    decline=enabled    encryption=multiple-contests    portal marks an empty ballot wholly blank=yes
&{CONTROL PER CONTEST}    blank votes=allowed    invalid votes=allowed    whole blank ballots=enabled    decline=enabled    encryption=single-contest    portal marks an empty ballot wholly blank=no
&{CONTROL NO DECLINE}    blank votes=allowed    invalid votes=allowed    whole blank ballots=enabled    decline=disabled    encryption=multiple-contests    portal marks an empty ballot wholly blank=yes
&{CONTROL NO WHOLE BLANK}    blank votes=allowed    invalid votes=allowed    whole blank ballots=disabled    decline=enabled    encryption=multiple-contests    portal marks an empty ballot wholly blank=no
&{CONTROL INVALID REFUSED}    blank votes=allowed    invalid votes=not-allowed    whole blank ballots=enabled    decline=enabled    encryption=multiple-contests    portal marks an empty ballot wholly blank=yes
&{CONTROL BLANK REFUSED}    blank votes=not-allowed    invalid votes=allowed    whole blank ballots=enabled    decline=enabled    encryption=multiple-contests    portal marks an empty ballot wholly blank=yes
&{CONTROL PER CONTEST NO WHOLE BLANK}    blank votes=allowed    invalid votes=allowed    whole blank ballots=disabled    decline=enabled    encryption=single-contest    portal marks an empty ballot wholly blank=no
&{CONTROL BLANK REFUSED NO WHOLE BLANK}    blank votes=not-allowed    invalid votes=allowed    whole blank ballots=disabled    decline=enabled    encryption=multiple-contests    portal marks an empty ballot wholly blank=no
&{CONTROL PER CONTEST BLANK REFUSED}    blank votes=not-allowed    invalid votes=allowed    whole blank ballots=enabled    decline=enabled    encryption=single-contest    portal marks an empty ballot wholly blank=no

*** Test Cases ***    ROW    VOTER    VOTING SCREEN    BALLOT    MAYOR    COUNCIL    MARKS
Row 01: Ada votes A for Mayor and X for Council    ${ROW 01}    Ada    continues    accepted    A    X    none
Row 01: Bo marks Mayor invalid and votes Y for Council    ${ROW 01}    Bo    continues    accepted    Invalid vote + invalid mark    Y    none
Row 01: Cy chooses Mayor's blank option and votes X for Council    ${ROW 01}    Cy    continues    accepted    Blank vote    X    none
Row 01: Di declines the whole election    ${ROW 01}    Di    not shown    accepted    nothing    nothing    declined
Row 01: Ed leaves both contests empty    ${ROW 01}    Ed    continues    accepted    nothing    nothing    none

Row 02: Ada votes A for Mayor and X for Council    ${ROW 02}    Ada    continues    accepted    A    X    none
Row 02: Bo marks Mayor invalid and votes Y for Council    ${ROW 02}    Bo    continues    accepted    nothing + invalid mark    Y    none
Row 02: Cy chooses Mayor's blank option and votes X for Council    ${ROW 02}    Cy    continues    accepted    Blank vote    X    none
Row 02: Ed leaves both contests empty    ${ROW 02}    Ed    continues    accepted    nothing    nothing    none

Row 03: Ada votes A for Mayor and X for Council    ${ROW 03}    Ada    continues    accepted    A    X    none
Row 03: Bo marks Mayor invalid and votes Y for Council    ${ROW 03}    Bo    warned    accepted    Invalid vote + invalid mark; alerts: explicit.alert    Y    none
Row 03: Cy chooses Mayor's blank option and votes X for Council    ${ROW 03}    Cy    continues    accepted    Blank vote    X    none
Row 03: Di declines the whole election    ${ROW 03}    Di    not shown    accepted    nothing    nothing    declined
Row 03: Ed leaves both contests empty    ${ROW 03}    Ed    continues    accepted    nothing    nothing    whole blank

Row 04: Ada votes A for Mayor and X for Council    ${ROW 04}    Ada    continues    accepted    A    X    none
Row 04: Bo marks Mayor invalid and votes Y for Council    ${ROW 04}    Bo    must change the ballot    -    -    -    -
Row 04: Cy chooses Mayor's blank option and votes X for Council    ${ROW 04}    Cy    continues    accepted    Blank vote    X    none
Row 04: Di declines the whole election    ${ROW 04}    Di    not shown    accepted    nothing    nothing    declined
Row 04: Ed leaves both contests empty    ${ROW 04}    Ed    continues    accepted    nothing    nothing    none

Row 05: Ada votes A for Mayor and X for Council    ${ROW 05}    Ada    continues    accepted    A    X    none
Row 05: Bo marks Mayor invalid and votes Y for Council    ${ROW 05}    Bo    continues    accepted    nothing + invalid mark    Y    none
Row 05: Cy chooses Mayor's blank option and votes X for Council    ${ROW 05}    Cy    continues    accepted    Blank vote    X    none
Row 05: Ed leaves both contests empty    ${ROW 05}    Ed    continues    accepted    nothing    nothing    none

Row 06: Ada votes A for Mayor and X for Council    ${ROW 06}    Ada    continues    accepted    A    X    none
Row 06: Bo marks Mayor invalid and votes Y for Council    ${ROW 06}    Bo    continues    accepted    nothing + invalid mark    Y    none
Row 06: Cy chooses Mayor's blank option and votes X for Council    ${ROW 06}    Cy    continues    accepted    Blank vote    X    none
Row 06: Ed leaves both contests empty    ${ROW 06}    Ed    warned    accepted    nothing; alerts: implicit.blankVote    nothing; alerts: implicit.blankVote    none

Row 07: Ada votes A for Mayor and X for Council    ${ROW 07}    Ada    continues    accepted    A    X    none
Row 07: Bo marks Mayor invalid and votes Y for Council    ${ROW 07}    Bo    continues    accepted    nothing + invalid mark    Y    none
Row 07: Cy chooses Mayor's blank option and votes X for Council    ${ROW 07}    Cy    continues    accepted    Blank vote    X    none
Row 07: Ed leaves both contests empty    ${ROW 07}    Ed    warned    accepted    nothing; alerts: implicit.blankVote    nothing; alerts: implicit.blankVote    none

Row 08: Ada votes A for Mayor and X for Council    ${ROW 08}    Ada    continues    accepted    A    X    none
Row 08: Bo marks Mayor invalid and votes Y for Council    ${ROW 08}    Bo    warned    accepted    Invalid vote + invalid mark; alerts: explicit.alert    Y    none
Row 08: Cy chooses Mayor's blank option and votes X for Council    ${ROW 08}    Cy    continues    accepted    Blank vote    X    none
Row 08: Di declines the whole election    ${ROW 08}    Di    not shown    accepted    nothing    nothing    declined
Row 08: Ed leaves both contests empty    ${ROW 08}    Ed    warned    accepted    nothing; alerts: implicit.blankVote    nothing; alerts: implicit.blankVote    whole blank

Row 09: Ada votes A for Mayor and X for Council    ${ROW 09}    Ada    continues    accepted    A    X    none
Row 09: Bo marks Mayor invalid and votes Y for Council    ${ROW 09}    Bo    must change the ballot    -    -    -    -
Row 09: Cy chooses Mayor's blank option and votes X for Council    ${ROW 09}    Cy    continues    accepted    Blank vote    X    none
Row 09: Ed leaves both contests empty    ${ROW 09}    Ed    warned    accepted    nothing; alerts: implicit.blankVote    nothing; alerts: implicit.blankVote    none

Row 10: Ada votes A for Mayor and X for Council    ${ROW 10}    Ada    continues    accepted    A    X    none
Row 10: Bo marks Mayor invalid and votes Y for Council    ${ROW 10}    Bo    continues    accepted    nothing + invalid mark    Y    none
Row 10: Cy chooses Mayor's blank option and votes X for Council    ${ROW 10}    Cy    continues    accepted    Blank vote    X    none
Row 10: Ed leaves both contests empty    ${ROW 10}    Ed    warned    accepted    nothing; alerts: implicit.blankVote    nothing; alerts: implicit.blankVote    none

Row 11: Ada votes A for Mayor and X for Council    ${ROW 11}    Ada    continues    accepted    A    X    none
Row 11: Bo marks Mayor invalid and votes Y for Council    ${ROW 11}    Bo    continues    accepted    Invalid vote + invalid mark    Y    none
Row 11: Cy chooses Mayor's blank option and votes X for Council    ${ROW 11}    Cy    continues    accepted    Blank vote    X    none
Row 11: Di declines the whole election    ${ROW 11}    Di    not shown    accepted    nothing    nothing    declined
Row 11: Ed leaves both contests empty    ${ROW 11}    Ed    continues    accepted    nothing; alerts: implicit.blankVote    nothing; alerts: implicit.blankVote    none

Row 12: Ada votes A for Mayor and X for Council    ${ROW 12}    Ada    continues    accepted    A    X    none
Row 12: Bo marks Mayor invalid and votes Y for Council    ${ROW 12}    Bo    continues    accepted    Invalid vote + invalid mark    Y    none
Row 12: Cy chooses Mayor's blank option and votes X for Council    ${ROW 12}    Cy    continues    accepted    Blank vote    X    none
Row 12: Ed leaves both contests empty    ${ROW 12}    Ed    continues    accepted    nothing; alerts: implicit.blankVote    nothing; alerts: implicit.blankVote    none

Row 13: Ada votes A for Mayor and X for Council    ${ROW 13}    Ada    continues    accepted    A    X    none
Row 13: Bo marks Mayor invalid and votes Y for Council    ${ROW 13}    Bo    warned    accepted    Invalid vote + invalid mark; alerts: explicit.alert    Y    none
Row 13: Cy chooses Mayor's blank option and votes X for Council    ${ROW 13}    Cy    continues    accepted    Blank vote    X    none
Row 13: Di declines the whole election    ${ROW 13}    Di    not shown    accepted    nothing    nothing    declined
Row 13: Ed leaves both contests empty    ${ROW 13}    Ed    continues    accepted    nothing; alerts: implicit.blankVote    nothing; alerts: implicit.blankVote    none

Row 14: Ada votes A for Mayor and X for Council    ${ROW 14}    Ada    continues    accepted    A    X    none
Row 14: Bo marks Mayor invalid and votes Y for Council    ${ROW 14}    Bo    must change the ballot    -    -    -    -
Row 14: Cy chooses Mayor's blank option and votes X for Council    ${ROW 14}    Cy    continues    accepted    Blank vote    X    none
Row 14: Ed leaves both contests empty    ${ROW 14}    Ed    continues    accepted    nothing; alerts: implicit.blankVote    nothing; alerts: implicit.blankVote    none

Row 15: Ada votes A for Mayor and X for Council    ${ROW 15}    Ada    continues    accepted    A    X    none
Row 15: Bo marks Mayor invalid and votes Y for Council    ${ROW 15}    Bo    continues    accepted    Invalid vote + invalid mark    Y    none
Row 15: Cy chooses Mayor's blank option and votes X for Council    ${ROW 15}    Cy    continues    accepted    Blank vote    X    none
Row 15: Ed leaves both contests empty    ${ROW 15}    Ed    continues    accepted    nothing; alerts: implicit.blankVote    nothing; alerts: implicit.blankVote    none

Row 16: Ada votes A for Mayor and X for Council    ${ROW 16}    Ada    continues    accepted    A    X    none
Row 16: Bo marks Mayor invalid and votes Y for Council    ${ROW 16}    Bo    continues    accepted    Invalid vote + invalid mark    Y    none
Row 16: Cy chooses Mayor's blank option and votes X for Council    ${ROW 16}    Cy    continues    accepted    Blank vote    X    none
Row 16: Ed leaves both contests empty    ${ROW 16}    Ed    must change the ballot    -    -    -    -

Row 17: Ada votes A for Mayor and X for Council    ${ROW 17}    Ada    continues    accepted    A    X    none
Row 17: Bo marks Mayor invalid and votes Y for Council    ${ROW 17}    Bo    continues    accepted    nothing + invalid mark    Y    none
Row 17: Cy chooses Mayor's blank option and votes X for Council    ${ROW 17}    Cy    continues    accepted    Blank vote    X    none
Row 17: Ed leaves both contests empty    ${ROW 17}    Ed    must change the ballot    -    -    -    -

Row 18: Ada votes A for Mayor and X for Council    ${ROW 18}    Ada    continues    accepted    A    X    none
Row 18: Bo marks Mayor invalid and votes Y for Council    ${ROW 18}    Bo    warned    accepted    nothing + invalid mark; alerts: explicit.alert    Y    none
Row 18: Cy chooses Mayor's blank option and votes X for Council    ${ROW 18}    Cy    continues    accepted    Blank vote    X    none
Row 18: Ed leaves both contests empty    ${ROW 18}    Ed    must change the ballot    -    -    -    -

Row 19: Ada votes A for Mayor and X for Council    ${ROW 19}    Ada    continues    accepted    A    X    none
Row 19: Bo marks Mayor invalid and votes Y for Council    ${ROW 19}    Bo    must change the ballot    -    -    -    -
Row 19: Cy chooses Mayor's blank option and votes X for Council    ${ROW 19}    Cy    continues    accepted    Blank vote    X    none
Row 19: Ed leaves both contests empty    ${ROW 19}    Ed    must change the ballot    -    -    -    -

Row 20: Ada votes A for Mayor and X for Council    ${ROW 20}    Ada    continues    accepted    A    X    none
Row 20: Bo marks Mayor invalid and votes Y for Council    ${ROW 20}    Bo    continues    accepted    Invalid vote + invalid mark    Y    none
Row 20: Cy chooses Mayor's blank option and votes X for Council    ${ROW 20}    Cy    continues    accepted    Blank vote    X    none
Row 20: Di declines the whole election    ${ROW 20}    Di    not shown    accepted    nothing    nothing    declined
Row 20: Ed leaves both contests empty    ${ROW 20}    Ed    must change the ballot    -    -    -    -

Control base: Ada votes A for Mayor and X for Council    ${CONTROL BASE}    Ada    continues    accepted    A    X    none
Control base: Bo marks Mayor invalid and votes Y for Council    ${CONTROL BASE}    Bo    continues    accepted    Invalid vote + invalid mark    Y    none
Control base: Cy chooses Mayor's blank option and votes X for Council    ${CONTROL BASE}    Cy    continues    accepted    Blank vote    X    none
Control base: Di declines the whole election    ${CONTROL BASE}    Di    not shown    accepted    nothing    nothing    declined
Control base: Ed leaves both contests empty    ${CONTROL BASE}    Ed    continues    accepted    nothing    nothing    whole blank

Control per contest: Ada votes A for Mayor and X for Council    ${CONTROL PER CONTEST}    Ada    continues    accepted    A    X    none
Control per contest: Bo marks Mayor invalid and votes Y for Council    ${CONTROL PER CONTEST}    Bo    continues    accepted    nothing + invalid mark    Y    none
Control per contest: Cy chooses Mayor's blank option and votes X for Council    ${CONTROL PER CONTEST}    Cy    continues    accepted    Blank vote    X    none
Control per contest: Ed leaves both contests empty    ${CONTROL PER CONTEST}    Ed    continues    accepted    nothing    nothing    none

Control no decline: Ada votes A for Mayor and X for Council    ${CONTROL NO DECLINE}    Ada    continues    accepted    A    X    none
Control no decline: Bo marks Mayor invalid and votes Y for Council    ${CONTROL NO DECLINE}    Bo    continues    accepted    Invalid vote + invalid mark    Y    none
Control no decline: Cy chooses Mayor's blank option and votes X for Council    ${CONTROL NO DECLINE}    Cy    continues    accepted    Blank vote    X    none
Control no decline: Ed leaves both contests empty    ${CONTROL NO DECLINE}    Ed    continues    accepted    nothing    nothing    whole blank

Control no whole blank: Ada votes A for Mayor and X for Council    ${CONTROL NO WHOLE BLANK}    Ada    continues    accepted    A    X    none
Control no whole blank: Bo marks Mayor invalid and votes Y for Council    ${CONTROL NO WHOLE BLANK}    Bo    continues    accepted    Invalid vote + invalid mark    Y    none
Control no whole blank: Cy chooses Mayor's blank option and votes X for Council    ${CONTROL NO WHOLE BLANK}    Cy    continues    accepted    Blank vote    X    none
Control no whole blank: Di declines the whole election    ${CONTROL NO WHOLE BLANK}    Di    not shown    accepted    nothing    nothing    declined
Control no whole blank: Ed leaves both contests empty    ${CONTROL NO WHOLE BLANK}    Ed    continues    accepted    nothing    nothing    none

Control invalid refused: Ada votes A for Mayor and X for Council    ${CONTROL INVALID REFUSED}    Ada    continues    accepted    A    X    none
Control invalid refused: Bo marks Mayor invalid and votes Y for Council    ${CONTROL INVALID REFUSED}    Bo    must change the ballot    -    -    -    -
Control invalid refused: Cy chooses Mayor's blank option and votes X for Council    ${CONTROL INVALID REFUSED}    Cy    continues    accepted    Blank vote    X    none
Control invalid refused: Di declines the whole election    ${CONTROL INVALID REFUSED}    Di    not shown    accepted    nothing    nothing    declined
Control invalid refused: Ed leaves both contests empty    ${CONTROL INVALID REFUSED}    Ed    continues    accepted    nothing    nothing    whole blank

Control blank refused: Ada votes A for Mayor and X for Council    ${CONTROL BLANK REFUSED}    Ada    continues    accepted    A    X    none
Control blank refused: Bo marks Mayor invalid and votes Y for Council    ${CONTROL BLANK REFUSED}    Bo    continues    accepted    Invalid vote + invalid mark    Y    none
Control blank refused: Cy chooses Mayor's blank option and votes X for Council    ${CONTROL BLANK REFUSED}    Cy    continues    accepted    Blank vote    X    none
Control blank refused: Di declines the whole election    ${CONTROL BLANK REFUSED}    Di    not shown    accepted    nothing    nothing    declined
Control blank refused: Ed leaves both contests empty    ${CONTROL BLANK REFUSED}    Ed    must change the ballot    -    -    -    -

Control per contest no whole blank: Ada votes A for Mayor and X for Council    ${CONTROL PER CONTEST NO WHOLE BLANK}    Ada    continues    accepted    A    X    none
Control per contest no whole blank: Bo marks Mayor invalid and votes Y for Council    ${CONTROL PER CONTEST NO WHOLE BLANK}    Bo    continues    accepted    nothing + invalid mark    Y    none
Control per contest no whole blank: Cy chooses Mayor's blank option and votes X for Council    ${CONTROL PER CONTEST NO WHOLE BLANK}    Cy    continues    accepted    Blank vote    X    none
Control per contest no whole blank: Ed leaves both contests empty    ${CONTROL PER CONTEST NO WHOLE BLANK}    Ed    continues    accepted    nothing    nothing    none

Control blank refused no whole blank: Ada votes A for Mayor and X for Council    ${CONTROL BLANK REFUSED NO WHOLE BLANK}    Ada    continues    accepted    A    X    none
Control blank refused no whole blank: Bo marks Mayor invalid and votes Y for Council    ${CONTROL BLANK REFUSED NO WHOLE BLANK}    Bo    continues    accepted    Invalid vote + invalid mark    Y    none
Control blank refused no whole blank: Cy chooses Mayor's blank option and votes X for Council    ${CONTROL BLANK REFUSED NO WHOLE BLANK}    Cy    continues    accepted    Blank vote    X    none
Control blank refused no whole blank: Di declines the whole election    ${CONTROL BLANK REFUSED NO WHOLE BLANK}    Di    not shown    accepted    nothing    nothing    declined
Control blank refused no whole blank: Ed leaves both contests empty    ${CONTROL BLANK REFUSED NO WHOLE BLANK}    Ed    must change the ballot    -    -    -    -

Control per contest blank refused: Ada votes A for Mayor and X for Council    ${CONTROL PER CONTEST BLANK REFUSED}    Ada    continues    accepted    A    X    none
Control per contest blank refused: Bo marks Mayor invalid and votes Y for Council    ${CONTROL PER CONTEST BLANK REFUSED}    Bo    continues    accepted    nothing + invalid mark    Y    none
Control per contest blank refused: Cy chooses Mayor's blank option and votes X for Council    ${CONTROL PER CONTEST BLANK REFUSED}    Cy    continues    accepted    Blank vote    X    none
Control per contest blank refused: Ed leaves both contests empty    ${CONTROL PER CONTEST BLANK REFUSED}    Ed    must change the ballot    -    -    -    -
