# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation     The published ballot carries the write-in, cumulative and ranking settings of a contest.
...
...               On the stack these settings have no service behaviour this lane can observe
...               with an ordinary cast: write-in text is encoded only when write-ins are allowed
...               (raw_ballot.rs:145) but the decoded text is not stored in any result table,
...               the cumulative checkbox count bounds marks only under a cumulative counting
...               algorithm (services/tally_sheet_validation.rs:55-64), not under the plurality
...               count used here, and the duplicated-rank and preference-gap policies
...               make the decoder record the same error for both values
...               (checker.rs:309-350) while only the portal's warning or prevention differs.
...               This suite therefore checks the contract: import, stored contest row and the
...               ballot style the release publishes. The voter-facing behaviour belongs to the
...               voting portal (requests/ballot-portal-1.md).
...
...               One event, two elections, one import, one key ceremony, one publication, no tally.
Library           BallotService.py
Suite Setup       Two elections publish opposite contest settings
Suite Teardown    Archive the event and remove the local fixture
Test Template     The published ballot of the row carries
Test Tags         lane-stack    family:ballot-meaning    layer:import-persistence-publication-contract

*** Variables ***
&{FIRST}          blank votes=allowed    invalid votes=allowed    whole blank ballots=disabled    decline=disabled
...               Mayor contest allow_writeins=true    Mayor contest base32_writeins=true
...               Mayor contest cumulative_number_of_checkboxes=3
...               Mayor contest duplicated_rank_policy="allowed-warn-and-dialog"
...               Mayor contest preference_gaps_policy="allowed-warn-and-dialog"
&{SECOND}         blank votes=allowed    invalid votes=allowed    whole blank ballots=disabled    decline=disabled
...               Mayor contest allow_writeins=false    Mayor contest base32_writeins=false
...               Mayor contest cumulative_number_of_checkboxes=1
...               Mayor contest duplicated_rank_policy="not-allowed-warn-and-dialog"
...               Mayor contest preference_gaps_policy="not-allowed-warn-and-dialog"

*** Test Cases ***
The published ballot carries write-ins allowed    First    allow_writeins    true
The published ballot carries write-ins not allowed    Second    allow_writeins    false
The published ballot carries base32 write-in text    First    base32_writeins    true
The published ballot carries write-in text that is not base32    Second    base32_writeins    false
The published ballot carries three cumulative checkboxes    First    cumulative_number_of_checkboxes    3
The published ballot carries one cumulative checkbox    Second    cumulative_number_of_checkboxes    1
The published ballot carries duplicated ranks allowed with a warning    First    duplicated_rank_policy    "allowed-warn-and-dialog"
The published ballot carries duplicated ranks refused with a warning    Second    duplicated_rank_policy    "not-allowed-warn-and-dialog"
The published ballot carries preference gaps allowed with a warning    First    preference_gaps_policy    "allowed-warn-and-dialog"
The published ballot carries preference gaps refused with a warning    Second    preference_gaps_policy    "not-allowed-warn-and-dialog"

*** Keywords ***
Two elections publish opposite contest settings
    Given one multiple-contests event holds an election for every row    First=${FIRST}    Second=${SECOND}
    When the administrator imports it, completes the key ceremony and publishes every ballot

The published ballot of the row carries
    [Arguments]    ${row}    ${path}    ${value}
    Then the published ballot of ${row} carries the Mayor contest setting "${path}" as ${value}
