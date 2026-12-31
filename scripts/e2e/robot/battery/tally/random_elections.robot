# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Seeded random elections counted by velvet and by an independent reference count.
...
...              Each seed draws a whole election (step-robot's RandomElections): one feasible row of the
...              system, marks, ranks, sheets and weights batteries of the planning model, then two to four
...              areas, one to three contests of three to six candidates, 20 to 200 ballots with blank,
...              explicit and implicit invalid, over- and under-votes, and approved or other paper sheets.
...              battery_rules builds the ballot styles, encodes and decodes every ballot and gives the
...              voting screen's verdict; velvet counts the ballots the screen lets through. The reference
...              count, written from the product's rules without its code, must give the same figures,
...              and velvet's results must add up whatever the reference says.
...
...              A failing election is shrunk and recorded as random-election/<seed>.json in the results
...              directory; the failure message prints the command that replays it. ${RANDOM_SEED} is the
...              battery's seed (run-battery.sh --seed, 1 on pull requests, the run id at night), and at
...              night ${RANDOM_EXTRA_SEEDS} more seeds are derived from it.
Library          RandomElections
Test Tags        lane-core    layer:tally-behaviour    scope:contest    scope:area

*** Variables ***
${RANDOM_SEED}           1
${RANDOM_EXTRA_SEEDS}    0

*** Test Cases ***
Velvet counts the random elections of the fixed seeds and the pinned elections as the reference does
    Given the random elections of the fixed seeds and the pinned elections
    And ${RANDOM_EXTRA_SEEDS} more seeds derived from ${RANDOM_SEED}
    When velvet counts each election
    Then every count matches the reference and keeps the invariants

Velvet counts the random election of RANDOM_SEED as the reference does
    Given the random election of seed ${RANDOM_SEED}
    When velvet counts each election
    Then every count matches the reference and keeps the invariants
