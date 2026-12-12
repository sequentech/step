# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Voter portal review family, covering rows PC-01 to PC-08.
...
...              Five settings: the council contest's maximum selections (1 or 2) and its
...              unfilled-positions policy (allowed, or confirm in review); the election's cast
...              confirmation (off, on) and audit button placement (beside the cast button, or in
...              the ballot ID help); the contest's candidate order (alphabetical, or custom Carol,
...              Alice, Bob). Every row has the same voter: select Alice only, challenge that
...              ballot once, start again, select Alice only and cast the fresh ballot.
...
...              The three interacting settings (maximum, unfilled policy, confirmation) take all
...              eight combinations; placement and order ride along so that every pair of levels
...              of the five settings appears. Rule at cast: when a contest asking to confirm
...              unfilled positions has fewer selections than its maximum, the unfilled positions
...              dialog appears and accepting it casts with no second question; otherwise the cast
...              confirmation appears when the election asks for it; otherwise the ballot is cast.
...              See README.md and family.json.
Resource         voter-review.resource
Test Timeout     10 minutes
Test Teardown    Close the voter session and the fixture
Test Tags        lane-browser    family:portal-review    nightly    layer:portal-behaviour
...              scope:contest    scope:contest.presentation    scope:election.presentation


*** Test Cases ***
PC-01 At most one, unfilled allowed, no confirmation, audit beside cast, alphabetical: cast with no dialog
    Given an event with one election and one council contest for Alice, Bob and Carol
    And the council contest allows at most 1 selections
    And the council contest allows unfilled positions without asking
    And the election casts without a confirmation question
    And the audit button is shown beside the cast button
    And candidates are listed alphabetically
    When the administrator imports the event, prepares it and opens online voting
    Then the published ballot should carry    1    allowed    false    show    alphabetical
    When the voter signs in to the voting portal
    And the voter starts voting
    Then the candidates should be listed as    Alice    Bob    Carol
    And the contest instruction should read "Vote for no more than 1"
    And the contest legend should read "Council seats Select up to 1 option"
    When the voter selects only Alice and continues to review
    Then no warning should appear before the review
    And the review should show only Alice
    And the audit button should be placed in the action row
    And the voter challenges one ballot for Alice and it opens correctly
    And the challenged ballot should carry the under-vote alert: no
    When the voter starts again and reviews Alice alone
    And the voter casts the ballot
    Then the dialog at cast should be none
    And the fresh ballot is stored once and counted for Alice

PC-02 At most one, unfilled allowed, confirmation on, audit in help, custom order: the cast confirmation
    Given an event with one election and one council contest for Alice, Bob and Carol
    And the council contest allows at most 1 selections
    And the council contest allows unfilled positions without asking
    And the election asks for confirmation before casting
    And the audit button is shown inside the ballot ID help
    And candidates are listed in the custom order
    When the administrator imports the event, prepares it and opens online voting
    Then the published ballot should carry    1    allowed    true    show-in-help    custom
    When the voter signs in to the voting portal
    And the voter starts voting
    Then the candidates should be listed as    Carol    Alice    Bob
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
    When the voter accepts the dialog
    Then the ballot should be cast without a second confirmation
    And the fresh ballot is stored once and counted for Alice

PC-03 At most one, confirm unfilled, no confirmation, audit in help, alphabetical: cast with no dialog
    [Tags]    pr    four-corner
    Given an event with one election and one council contest for Alice, Bob and Carol
    And the council contest allows at most 1 selections
    And the council contest asks to confirm unfilled positions in review
    And the election casts without a confirmation question
    And the audit button is shown inside the ballot ID help
    And candidates are listed alphabetically
    When the administrator imports the event, prepares it and opens online voting
    Then the published ballot should carry    1    warn-and-confirm-in-review    false    show-in-help    alphabetical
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
    Then the dialog at cast should be none
    And the fresh ballot is stored once and counted for Alice

PC-04 At most one, confirm unfilled, confirmation on, audit beside cast, custom order: the cast confirmation
    Given an event with one election and one council contest for Alice, Bob and Carol
    And the council contest allows at most 1 selections
    And the council contest asks to confirm unfilled positions in review
    And the election asks for confirmation before casting
    And the audit button is shown beside the cast button
    And candidates are listed in the custom order
    When the administrator imports the event, prepares it and opens online voting
    Then the published ballot should carry    1    warn-and-confirm-in-review    true    show    custom
    When the voter signs in to the voting portal
    And the voter starts voting
    Then the candidates should be listed as    Carol    Alice    Bob
    And the contest instruction should read "Vote for no more than 1"
    And the contest legend should read "Council seats Select up to 1 option"
    When the voter selects only Alice and continues to review
    Then no warning should appear before the review
    And the review should show only Alice
    And the audit button should be placed in the action row
    And the voter challenges one ballot for Alice and it opens correctly
    And the challenged ballot should carry the under-vote alert: no
    When the voter starts again and reviews Alice alone
    And the voter casts the ballot
    Then the dialog at cast should be the cast confirmation
    When the voter accepts the dialog
    Then the ballot should be cast without a second confirmation
    And the fresh ballot is stored once and counted for Alice

PC-05 At most two, unfilled allowed, no confirmation, audit in help, custom order: cast with no dialog
    Given an event with one election and one council contest for Alice, Bob and Carol
    And the council contest allows at most 2 selections
    And the council contest allows unfilled positions without asking
    And the election casts without a confirmation question
    And the audit button is shown inside the ballot ID help
    And candidates are listed in the custom order
    When the administrator imports the event, prepares it and opens online voting
    Then the published ballot should carry    2    allowed    false    show-in-help    custom
    When the voter signs in to the voting portal
    And the voter starts voting
    Then the candidates should be listed as    Carol    Alice    Bob
    And the contest instruction should read "Vote for no more than 2"
    And the contest legend should read "Council seats Select up to 2 options"
    When the voter selects only Alice and continues to review
    Then no warning should appear before the review
    And the review should show only Alice
    And the audit button should be placed in the ballot ID help
    And the voter challenges one ballot for Alice and it opens correctly
    And the challenged ballot should carry the under-vote alert: no
    When the voter starts again and reviews Alice alone
    And the voter casts the ballot
    Then the dialog at cast should be none
    And the fresh ballot is stored once and counted for Alice

PC-06 At most two, unfilled allowed, confirmation on, audit beside cast, alphabetical: the cast confirmation
    Given an event with one election and one council contest for Alice, Bob and Carol
    And the council contest allows at most 2 selections
    And the council contest allows unfilled positions without asking
    And the election asks for confirmation before casting
    And the audit button is shown beside the cast button
    And candidates are listed alphabetically
    When the administrator imports the event, prepares it and opens online voting
    Then the published ballot should carry    2    allowed    true    show    alphabetical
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
    And the challenged ballot should carry the under-vote alert: no
    When the voter starts again and reviews Alice alone
    And the voter casts the ballot
    Then the dialog at cast should be the cast confirmation
    When the voter accepts the dialog
    Then the ballot should be cast without a second confirmation
    And the fresh ballot is stored once and counted for Alice

PC-07 At most two, confirm unfilled, no confirmation, audit beside cast, custom order: the unfilled positions dialog
    Given an event with one election and one council contest for Alice, Bob and Carol
    And the council contest allows at most 2 selections
    And the council contest asks to confirm unfilled positions in review
    And the election casts without a confirmation question
    And the audit button is shown beside the cast button
    And candidates are listed in the custom order
    When the administrator imports the event, prepares it and opens online voting
    Then the published ballot should carry    2    warn-and-confirm-in-review    false    show    custom
    When the voter signs in to the voting portal
    And the voter starts voting
    Then the candidates should be listed as    Carol    Alice    Bob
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

PC-08 At most two, confirm unfilled, confirmation on, audit in help, alphabetical: only the unfilled positions dialog
    [Tags]    pr    four-corner
    Given an event with one election and one council contest for Alice, Bob and Carol
    And the council contest allows at most 2 selections
    And the council contest asks to confirm unfilled positions in review
    And the election asks for confirmation before casting
    And the audit button is shown inside the ballot ID help
    And candidates are listed alphabetically
    When the administrator imports the event, prepares it and opens online voting
    Then the published ballot should carry    2    warn-and-confirm-in-review    true    show-in-help    alphabetical
    When the voter signs in to the voting portal
    Then a screenshot named demo-PC-08/01-after-login-election-list is saved
    When the voter starts voting
    Then the candidates should be listed as    Alice    Bob    Carol
    And the contest instruction should read "Vote for no more than 2"
    And the contest legend should read "Council seats Select up to 2 options"
    And a screenshot named demo-PC-08/02-voting-screen-candidates is saved
    When the voter selects only Alice and continues to review
    Then no warning should appear before the review
    And the review should show only Alice
    And a screenshot named demo-PC-08/03-review is saved
    And the audit button should be placed in the ballot ID help
    And a screenshot of the ballot ID help named demo-PC-08/04-ballot-id-help-audit is saved
    And the voter challenges one ballot for Alice and it opens correctly    demo-PC-08/05-audit-screen
    And the challenged ballot should carry the under-vote alert: yes
    When the voter starts again and reviews Alice alone
    And the voter casts the ballot
    Then the dialog at cast should be unfilled positions: Council seats 1 of 2
    And a screenshot of the open dialog named demo-PC-08/06-unfilled-positions-dialog is saved
    When the voter accepts the dialog
    Then the ballot should be cast without a second confirmation
    And the fresh ballot is stored once and counted for Alice    demo-PC-08/07-receipt
