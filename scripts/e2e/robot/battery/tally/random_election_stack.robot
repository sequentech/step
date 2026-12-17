# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    A seeded random election run end to end on the stack and checked against the reference count.
...
...              The seed draws the election as the core suite random_elections.robot does; the stack runs its
...              first 30 ballots (step-robot's RandomElectionStack). The election is imported with one
...              synthetic voter per ballot in its area, the trustees complete the automatic key ceremony,
...              every ballot the voting screen accepts is encrypted and cast, every paper sheet is entered
...              through harvest and reviewed as drawn (approved, disapproved or left pending), and the
...              tally's stored contest, area and parent-area results and instant-runoff rounds must match
...              the reference count. ${RANDOM_SEED} is the battery's seed (1 on pull requests, the run id at
...              night); at night ${RANDOM_STACK_SEEDS} elections run, the first of ${RANDOM_SEED} and the rest
...              derived from it. The pinned stack elections of tally/random-seeds.json run on every pull
...              request, so the stack also counts nested and side-by-side areas, mixed algorithms, weights,
...              write-ins and paper sheets of every status there.
Library          RandomElectionStack
Test Teardown    Archive the random election event
Test Timeout     60 minutes
Test Tags        lane-stack    layer:tally-behaviour    scope:contest    scope:area

*** Variables ***
${RANDOM_SEED}           1
${RANDOM_STACK_SEEDS}    1

*** Test Cases ***
The stack stores the results of the random election of RANDOM_SEED as the reference counts them
    Given the random elections of seed ${RANDOM_SEED} for the stack, ${RANDOM_STACK_SEEDS} in all
    When each election is imported, voted and tallied on the stack
    Then every stored result matches the reference and keeps the invariants

The stack stores the results of the pinned stack elections as the reference counts them
    Given the pinned stack elections
    When each election is imported, voted and tallied on the stack
    Then every stored result matches the reference and keeps the invariants
