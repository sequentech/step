# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Five voters may choose up to two council members each.
Library          PluralityElection
Test Teardown    Remove the local voter fixture and CLI session
Test Tags        smoke    plurality-at-large    online    automatic-ceremonies

*** Variables ***
${ELECTORATE}    5

*** Test Cases ***
Five ballots elect two council members
    Given a two-seat plurality-at-large election with ${ELECTORATE} eligible voters
    And the import should keep the area, the area's contest, the titles and a revote limit of 1
    When two trustees complete the automatic key ceremony
    And the administrator publishes the ballot and opens online voting
    And five different voters cast these ballots    Alice,Bob    Alice,Bob    Alice,Carol    Bob    Alice
    Then every receipt should name the event, hold the submitted ciphertext and carry a cast signature
    When the administrator closes voting and completes the tally
    Then there should be 5 valid ballots, 0 blank ballots and 0 invalid ballots
    And the candidate totals should be    Alice=4    Bob=3    Carol=1
    And the elected candidates in order should be    Alice    Bob

A hundred thousand ballots in ten areas are tallied no slower than the recorded runs
    [Documentation]    The tally benchmark. 100,000 voters in ten areas of one contest each
    ...                have a ballot in the box: in every area four voters cast through the
    ...                voting portal and step-cli's duplicate-votes copies their ballots to
    ...                the area's other voters through the ballot box's own rules. The tally
    ...                runs under the CPU and memory limits of
    ...                .devcontainer/docker-compose-robot-benchmark.yml. Its time is compared
    ...                with the runs the base branch recorded (STEP_ROBOT_TALLY_BASELINE),
    ...                scaled by each runner's single-core speed: it fails when it is more
    ...                than 10% slower, or more than the recorded runs' own spread when that
    ...                is wider. Each run's time is in tally-benchmark/ in the lane's output.
    [Tags]    benchmark    -smoke
    Given a two-seat plurality-at-large election with 100000 eligible voters in 10 areas
    When two trustees complete the automatic key ceremony
    And the administrator publishes the ballot and opens online voting
    And the voters of every area cast these ballots    Alice,Bob=4000    Alice,Carol=3000    Bob=2000    Carol=1000
    When the administrator closes voting and completes the tally
    Then there should be 100000 valid ballots, 0 blank ballots and 0 invalid ballots
    And the candidate totals should be    Alice=70000    Bob=60000    Carol=40000
    And the elected candidates in order should be    Alice    Bob
    And the tally should take no longer than its recorded runs allow
