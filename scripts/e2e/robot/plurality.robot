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

Eight voters at a time cast ballots no slower than the recorded runs
    [Documentation]    Votes per second. 6,000 voters in two areas; eight virtual voters at a
    ...                time each sign a voter in on the event's realm and cast a ballot
    ...                encrypted beforehand through the voting portal's InsertCastVote, one
    ...                voter after another. Casts completed in the first 15 seconds warm the
    ...                stack up; those completed in the next 60 count. Accepted casts per
    ...                second and the cast latency's p50 are judged against the recorded
    ...                runs (15%); the latency's p99, the sign-in and the bytes per ballot
    ...                of the ballot box (and on OVCS of the electoral log) are reported
    ...                only. Any refused cast, a window that completed no cast or a ballot
    ...                box that holds other than the accepted casts fails the case. See
    ...                "Benchmarks" in the battery's run guide.
    [Tags]    benchmark    -smoke
    Given this case is the cast load benchmark
    And a two-seat plurality-at-large election with 6000 eligible voters in 2 areas
    And two trustees complete the automatic key ceremony
    And the administrator publishes the ballot and opens online voting
    When 8 voters at a time cast ballots for 60 seconds after a 15-second warm-up
    Then every benchmark of this case should be within its recorded runs

Ten thousand ballots in ten areas are tallied no slower than the recorded runs
    [Documentation]    The reference of the tally's scaling: the 100,000-ballot case below
    ...                judges its marginal cost per ballot, its tally's time less this
    ...                one's over the 90,000 more ballots. Its own tally time is judged
    ...                against the recorded runs. 10,000 voters in ten areas, filled as
    ...                below. It waits for the results documents, so their generation does
    ...                not overlap the next case.
    [Tags]    benchmark    -smoke
    Given this case is the scaling tally benchmark
    And a two-seat plurality-at-large election with 10000 eligible voters in 10 areas
    When two trustees complete the automatic key ceremony
    And the administrator publishes the ballot and opens online voting
    And the voters of every area cast these ballots    Alice,Bob=400    Alice,Carol=300    Bob=200    Carol=100
    When the administrator closes voting and completes the tally
    Then the results documents should be generated
    And there should be 10000 valid ballots, 0 blank ballots and 0 invalid ballots
    And the candidate totals should be    Alice=7000    Bob=6000    Carol=4000
    And every benchmark of this case should be within its recorded runs

A hundred thousand ballots in ten areas are tallied no slower than the recorded runs
    [Documentation]    The tally benchmark. 100,000 voters in ten areas of one contest each
    ...                have a ballot in the box: in every area four voters cast through the
    ...                voting portal and step-cli's duplicate-votes copies their ballots to
    ...                the area's other voters through the ballot box's own rules. The tally
    ...                runs under the CPU and memory limits of
    ...                .devcontainer/docker-compose-robot-benchmark.yml. The key ceremony,
    ...                the tally, its marginal cost per ballot over the 10,000-ballot case,
    ...                its mixing, decryption and results per ballot, the results documents
    ...                (OVCS), the bytes per ballot of the ballot box and the bulletin
    ...                board, and each limited service's peak memory are judged against the
    ...                runs the base branch recorded (STEP_ROBOT_BENCHMARK_HISTORY); the
    ...                voter import and the ballot box's fill are reported only. See
    ...                "Benchmarks" in the battery's run guide. Each run's values are in
    ...                benchmarks/ in the run's results directory.
    [Tags]    benchmark    -smoke
    Given this case is the full tally benchmark
    And a two-seat plurality-at-large election with 100000 eligible voters in 10 areas
    When two trustees complete the automatic key ceremony
    And the administrator publishes the ballot and opens online voting
    And the voters of every area cast these ballots    Alice,Bob=4000    Alice,Carol=3000    Bob=2000    Carol=1000
    When the administrator closes voting and completes the tally
    Then the results documents should be generated
    And there should be 100000 valid ballots, 0 blank ballots and 0 invalid ballots
    And the candidate totals should be    Alice=70000    Bob=60000    Carol=40000
    And the elected candidates in order should be    Alice    Bob
    And every benchmark of this case should be within its recorded runs
