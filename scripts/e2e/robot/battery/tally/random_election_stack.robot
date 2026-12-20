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
...              write-ins and paper sheets of every status there. Every lot stored with the results must be
...              a draw of the reference's tie, redone from the one seed its tally run records.
...
...              The tie-break case runs a pinned election as its contests leave their ties: the tally waits for
...              an administrator to resolve Mayor's tie (the submit_tally_resolution action, through step-cli),
...              and the rerun must elect the chosen candidate in Mayor and in the area that ties the same
...              candidates, keep the other area's tie pending, keep the candidates the first run's lots drew
...              for Council (carried from that run's seed and results) and draw from a fresh seed of its own.
...
...              The two-seat case runs a pinned election whose Board contest ties Ada, Bo and Cy for two seats
...              left to an external procedure, one tie-break record per seat: the administrator gives the
...              first seat to Ada and the second to Bo, then revises the first seat for Cy by naming its
...              record (step-cli submit-tally-resolution --resolution-id). The changed decision sets the
...              second seat's decision aside (superseded, kept but never applied), and the rerun waits for the
...              seat Ada and Bo now tie for in a new record. While it waits, the first seat is revised back
...              for Ada: the waiting record is set aside too, and the rerun waits for the seat Bo and Cy tie
...              for again instead of applying the set-aside decision for Bo; giving it to Cy elects Ada and
...              Cy. At every stop the session's records and their statuses must be the expected ones and the
...              stored results must match the reference count with the seats decided so far.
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

The stack keeps a lot's draw when a tie-break resolution reruns the tally
    Given the pinned stack election stack-external-and-lot-ties.json, its ties as its contests leave them
    When it is imported, voted and tallied on the stack until the tally waits for a tie-break
    And an administrator resolves the waiting tie for Bo
    Then the rerun elects the chosen candidate and keeps the candidates the lot drew

The stack revises the first seat of a tie for two seats left to an external procedure
    Given the pinned stack election stack-external-tie-two-seats.json, its tie for two seats left to an external procedure
    When it is imported, voted and tallied on the stack until the tally waits for the first seat
    And an administrator gives the first seat to Ada and the second to Bo
    And the administrator revises the first seat for Cy, naming its record
    Then the rerun sets the later seat aside and waits for the seat the revision leaves
    When the administrator revises the first seat for Ada, naming its record
    Then the rerun sets the later seat aside and waits for the seat the revision leaves
    And giving the seat left to Cy elects both
