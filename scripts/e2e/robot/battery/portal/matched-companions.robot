# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Voter portal review family, matched companions.
...
...              Each companion repeats a covering row (cast-dialogs.robot) with exactly one
...              setting changed. Its documentation names what must differ from the partner and
...              what must stay equal; both are literal expectations in the two cases.
...
...              Four-corner interaction, with the unfilled policy "confirm in review", audit in the
...              ballot ID help and alphabetical order throughout:
...              PC-03 (at most 1, no confirmation): no dialog.
...              PC-04c (at most 1, confirmation on): the cast confirmation.
...              PC-07c (at most 2, no confirmation): the unfilled positions dialog.
...              PC-08 (at most 2, confirmation on): the unfilled positions dialog only.
...              Turning confirmation on changes the dialog at cast when the maximum is 1 and
...              changes nothing when it is 2.
Resource         voter-review.resource
Test Timeout     10 minutes
Test Teardown    Close the voter session and the fixture
Test Tags        lane-browser    family:portal-review    nightly    pr    layer:portal-behaviour
...              scope:contest    scope:contest.presentation    scope:election.presentation


*** Test Cases ***
PC-08a Like PC-08 but candidates in the custom order: only the listed order changes
    [Documentation]    Partner PC-08. Must differ: candidates listed Carol, Alice, Bob instead of
    ...                Alice, Bob, Carol. Must stay equal: no warning at Next, review of Alice
    ...                alone, the opened challenge (Alice by candidate ID, first), no stored
    ...                challenge, the unfilled positions dialog only, one fresh ballot, the tally.
    [Tags]    matched-pair
    Given an event with one election and one council contest for Alice, Bob and Carol
    And the council contest allows at most 2 selections
    And the council contest asks to confirm unfilled positions in review
    And the election asks for confirmation before casting
    And the audit button is shown inside the ballot ID help
    And candidates are listed in the custom order
    When the administrator imports the event, prepares it and opens online voting
    Then the published ballot should carry    2    warn-and-confirm-in-review    true    show-in-help    custom
    When the voter signs in to the voting portal
    And the voter starts voting
    Then the candidates should be listed as    Carol    Alice    Bob
    And the contest instruction should read "Vote for no more than 2"
    And the contest legend should read "Council seats Select up to 2 options"
    And a screenshot named PC-08a-custom-order is saved
    When the voter selects only Alice and continues to review
    Then no warning should appear before the review
    And the review should show only Alice
    And the audit button should be placed in the ballot ID help
    And the voter challenges one ballot for Alice and it opens correctly
    And the challenged ballot should carry the under-vote alert: yes
    When the voter starts again and reviews Alice alone
    And the voter casts the ballot
    Then the dialog at cast should be unfilled positions: Council seats 1 of 2
    When the voter accepts the dialog
    Then the ballot should be cast without a second confirmation
    And the fresh ballot is stored once and counted for Alice

PC-08b Like PC-08 but the audit button beside the cast button: only its place changes
    [Documentation]    Partner PC-08. Must differ: the audit button sits in the action row instead
    ...                of the ballot ID help. Must stay equal: order Alice, Bob, Carol, no warning at
    ...                Next, review of Alice alone, the opened challenge, no stored challenge, the
    ...                unfilled positions dialog only, one fresh ballot, the tally.
    [Tags]    matched-pair
    Given an event with one election and one council contest for Alice, Bob and Carol
    And the council contest allows at most 2 selections
    And the council contest asks to confirm unfilled positions in review
    And the election asks for confirmation before casting
    And the audit button is shown beside the cast button
    And candidates are listed alphabetically
    When the administrator imports the event, prepares it and opens online voting
    Then the published ballot should carry    2    warn-and-confirm-in-review    true    show    alphabetical
    When the voter signs in to the voting portal
    And the voter starts voting
    Then the candidates should be listed as    Alice    Bob    Carol
    And the contest instruction should read "Vote for no more than 2"
    And the contest legend should read "Council seats Select up to 2 options"
    When the voter selects only Alice and continues to review
    Then no warning should appear before the review
    And the review should show only Alice
    And the audit button should be placed in the action row
    And the voter challenges one ballot for Alice and it opens correctly
    And the challenged ballot should carry the under-vote alert: yes
    When the voter starts again and reviews Alice alone
    And the voter casts the ballot
    Then the dialog at cast should be unfilled positions: Council seats 1 of 2
    When the voter accepts the dialog
    Then the ballot should be cast without a second confirmation
    And the fresh ballot is stored once and counted for Alice

PC-04c Like PC-03 but the election asks for confirmation: the cast confirmation appears
    [Documentation]    Partner PC-03. Must differ: the cast confirmation appears instead of no
    ...                dialog. Must stay equal: everything else, including no unfilled positions
    ...                dialog, because one selection fills a contest of at most one.
    [Tags]    matched-pair    four-corner
    Given an event with one election and one council contest for Alice, Bob and Carol
    And the council contest allows at most 1 selections
    And the council contest asks to confirm unfilled positions in review
    And the election asks for confirmation before casting
    And the audit button is shown inside the ballot ID help
    And candidates are listed alphabetically
    When the administrator imports the event, prepares it and opens online voting
    Then the published ballot should carry    1    warn-and-confirm-in-review    true    show-in-help    alphabetical
    When the voter signs in to the voting portal
    And the voter starts voting
    Then the candidates should be listed as    Alice    Bob    Carol
    And the contest instruction should read "Vote for no more than 1"
    And the contest legend should read "Council seats Select up to 1 option"
    When the voter selects only Alice and continues to review
    Then no warning should appear before the review
    And the review should show only Alice
    And the audit button should be placed in the ballot ID help
    And the voter challenges one ballot for Alice and it opens correctly
    And the challenged ballot should carry the under-vote alert: no
    When the voter starts again and reviews Alice alone
    And the voter casts the ballot
    Then the dialog at cast should be the cast confirmation
    And a screenshot of the open dialog named PC-04c-cast-confirmation is saved
    When the voter accepts the dialog
    Then the ballot should be cast without a second confirmation
    And the fresh ballot is stored once and counted for Alice

PC-07c Like PC-08 but without the cast confirmation: the dialogs stay the same
    [Documentation]    Partner PC-08. Must differ: nothing the voter sees. Must stay equal: the
    ...                unfilled positions dialog for Council seats 1 of 2 and, after accepting it,
    ...                no second question; every other observation.
    [Tags]    matched-pair    four-corner
    Given an event with one election and one council contest for Alice, Bob and Carol
    And the council contest allows at most 2 selections
    And the council contest asks to confirm unfilled positions in review
    And the election casts without a confirmation question
    And the audit button is shown inside the ballot ID help
    And candidates are listed alphabetically
    When the administrator imports the event, prepares it and opens online voting
    Then the published ballot should carry    2    warn-and-confirm-in-review    false    show-in-help    alphabetical
    When the voter signs in to the voting portal
    And the voter starts voting
    Then the candidates should be listed as    Alice    Bob    Carol
    And the contest instruction should read "Vote for no more than 2"
    And the contest legend should read "Council seats Select up to 2 options"
    When the voter selects only Alice and continues to review
    Then no warning should appear before the review
    And the review should show only Alice
    And the audit button should be placed in the ballot ID help
    And the voter challenges one ballot for Alice and it opens correctly
    And the challenged ballot should carry the under-vote alert: yes
    When the voter starts again and reviews Alice alone
    And the voter casts the ballot
    Then the dialog at cast should be unfilled positions: Council seats 1 of 2
    When the voter accepts the dialog
    Then the ballot should be cast without a second confirmation
    And the fresh ballot is stored once and counted for Alice
