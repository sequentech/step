# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    All 32 combinations of the review family's five settings, decided by the release
...              sequent-core code the voting portal runs as WASM, with no stack and no browser.
...
...              For each row the release publication function builds the ballot style from the
...              exported fixture with the five settings written in, the settings are read back
...              from that style, and the voter's selection (Alice only) goes through the voting
...              screen checks and the ballot checker. Literal rule: no row warns at Next; the
...              under-vote check flags the council contest exactly when it allows two selections
...              and asks to confirm unfilled positions in review. That flag is what the review
...              screen's unfilled positions dialog lists (services/UnfilledContests.ts); which
...              dialog appears at cast is decided in the portal and observed only in the
...              browser cases (cast-dialogs.robot, matched-companions.robot).
Library          ReviewRules.py
Suite Teardown   Remove the private rule files
Test Template    Review rules for Alice alone
Test Tags        lane-core    family:portal-review    layer:core-library
...              scope:contest    scope:contest.presentation    scope:election.presentation


*** Test Cases ***    MAXIMUM    UNFILLED POLICY    CONFIRMATION    AUDIT BUTTON    ORDER    AT NEXT    UNDER-VOTE CHECK
R01 At most 1, unfilled allowed, no confirmation, audit beside cast, alphabetical: Alice alone is not flagged
    1    allowed    false    show    alphabetical    no warning    not flagged
R02 At most 1, unfilled allowed, no confirmation, audit beside cast, custom order: Alice alone is not flagged
    1    allowed    false    show    custom    no warning    not flagged
R03 At most 1, unfilled allowed, no confirmation, audit in help, alphabetical: Alice alone is not flagged
    1    allowed    false    show-in-help    alphabetical    no warning    not flagged
R04 At most 1, unfilled allowed, no confirmation, audit in help, custom order: Alice alone is not flagged
    1    allowed    false    show-in-help    custom    no warning    not flagged
R05 At most 1, unfilled allowed, confirmation on, audit beside cast, alphabetical: Alice alone is not flagged
    1    allowed    true    show    alphabetical    no warning    not flagged
R06 At most 1, unfilled allowed, confirmation on, audit beside cast, custom order: Alice alone is not flagged
    1    allowed    true    show    custom    no warning    not flagged
R07 At most 1, unfilled allowed, confirmation on, audit in help, alphabetical: Alice alone is not flagged
    1    allowed    true    show-in-help    alphabetical    no warning    not flagged
R08 At most 1, unfilled allowed, confirmation on, audit in help, custom order: Alice alone is not flagged
    1    allowed    true    show-in-help    custom    no warning    not flagged
R09 At most 1, confirm unfilled, no confirmation, audit beside cast, alphabetical: Alice alone is not flagged
    1    warn-and-confirm-in-review    false    show    alphabetical    no warning    not flagged
R10 At most 1, confirm unfilled, no confirmation, audit beside cast, custom order: Alice alone is not flagged
    1    warn-and-confirm-in-review    false    show    custom    no warning    not flagged
R11 At most 1, confirm unfilled, no confirmation, audit in help, alphabetical: Alice alone is not flagged
    1    warn-and-confirm-in-review    false    show-in-help    alphabetical    no warning    not flagged
R12 At most 1, confirm unfilled, no confirmation, audit in help, custom order: Alice alone is not flagged
    1    warn-and-confirm-in-review    false    show-in-help    custom    no warning    not flagged
R13 At most 1, confirm unfilled, confirmation on, audit beside cast, alphabetical: Alice alone is not flagged
    1    warn-and-confirm-in-review    true    show    alphabetical    no warning    not flagged
R14 At most 1, confirm unfilled, confirmation on, audit beside cast, custom order: Alice alone is not flagged
    1    warn-and-confirm-in-review    true    show    custom    no warning    not flagged
R15 At most 1, confirm unfilled, confirmation on, audit in help, alphabetical: Alice alone is not flagged
    1    warn-and-confirm-in-review    true    show-in-help    alphabetical    no warning    not flagged
R16 At most 1, confirm unfilled, confirmation on, audit in help, custom order: Alice alone is not flagged
    1    warn-and-confirm-in-review    true    show-in-help    custom    no warning    not flagged
R17 At most 2, unfilled allowed, no confirmation, audit beside cast, alphabetical: Alice alone is not flagged
    2    allowed    false    show    alphabetical    no warning    not flagged
R18 At most 2, unfilled allowed, no confirmation, audit beside cast, custom order: Alice alone is not flagged
    2    allowed    false    show    custom    no warning    not flagged
R19 At most 2, unfilled allowed, no confirmation, audit in help, alphabetical: Alice alone is not flagged
    2    allowed    false    show-in-help    alphabetical    no warning    not flagged
R20 At most 2, unfilled allowed, no confirmation, audit in help, custom order: Alice alone is not flagged
    2    allowed    false    show-in-help    custom    no warning    not flagged
R21 At most 2, unfilled allowed, confirmation on, audit beside cast, alphabetical: Alice alone is not flagged
    2    allowed    true    show    alphabetical    no warning    not flagged
R22 At most 2, unfilled allowed, confirmation on, audit beside cast, custom order: Alice alone is not flagged
    2    allowed    true    show    custom    no warning    not flagged
R23 At most 2, unfilled allowed, confirmation on, audit in help, alphabetical: Alice alone is not flagged
    2    allowed    true    show-in-help    alphabetical    no warning    not flagged
R24 At most 2, unfilled allowed, confirmation on, audit in help, custom order: Alice alone is not flagged
    2    allowed    true    show-in-help    custom    no warning    not flagged
R25 At most 2, confirm unfilled, no confirmation, audit beside cast, alphabetical: Alice alone is flagged as under-voted
    2    warn-and-confirm-in-review    false    show    alphabetical    no warning    flagged
R26 At most 2, confirm unfilled, no confirmation, audit beside cast, custom order: Alice alone is flagged as under-voted
    2    warn-and-confirm-in-review    false    show    custom    no warning    flagged
R27 At most 2, confirm unfilled, no confirmation, audit in help, alphabetical: Alice alone is flagged as under-voted
    2    warn-and-confirm-in-review    false    show-in-help    alphabetical    no warning    flagged
R28 At most 2, confirm unfilled, no confirmation, audit in help, custom order: Alice alone is flagged as under-voted
    2    warn-and-confirm-in-review    false    show-in-help    custom    no warning    flagged
R29 At most 2, confirm unfilled, confirmation on, audit beside cast, alphabetical: Alice alone is flagged as under-voted
    2    warn-and-confirm-in-review    true    show    alphabetical    no warning    flagged
R30 At most 2, confirm unfilled, confirmation on, audit beside cast, custom order: Alice alone is flagged as under-voted
    2    warn-and-confirm-in-review    true    show    custom    no warning    flagged
R31 At most 2, confirm unfilled, confirmation on, audit in help, alphabetical: Alice alone is flagged as under-voted
    2    warn-and-confirm-in-review    true    show-in-help    alphabetical    no warning    flagged
R32 At most 2, confirm unfilled, confirmation on, audit in help, custom order: Alice alone is flagged as under-voted
    2    warn-and-confirm-in-review    true    show-in-help    custom    no warning    flagged


*** Keywords ***
Review rules for Alice alone
    [Arguments]    ${max}    ${unfilled}    ${confirm}    ${audit}    ${order}    ${at_next}    ${check}
    Given the release publishes the council contest with    ${max}    ${unfilled}    ${confirm}    ${audit}    ${order}
    Then the ballot style should carry
    ...    contests.0.max_votes=${max}
    ...    contests.0.min_votes=0
    ...    contests.0.presentation.under_vote_policy=${unfilled}
    ...    election_presentation.cast_vote_confirm=${confirm}
    ...    election_presentation.audit_button_cfg=${audit}
    ...    contests.0.presentation.candidates_order=${order}
    When the voter selects only Alice
    Then at Next the voting screen should show ${at_next}
    And the council contest should be ${check} by the under-vote check
