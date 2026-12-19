# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Who may vote, when, and how often: five election settings, one voter.
...
...              Every row keeps the same intention. The voter signs in, votes Alice,
...              changes to Bob, and after the administrator closes the election by hand
...              (closed by hand, with no scheduled close) tries Carol from the session
...              opened before the close. The grace period is 600 seconds wherever it
...              applies. Where the product seals ballot boxes (OVCS), every row keeps the
...              default Ballot Box Seal Policy, seal at close, and a channel that never
...              opened may still close so the box can be sealed: A6 checks this after a
...              missing report prevented opening. Release 10.1 has no ballot box seals and
...              refuses that close: its A6 row keeps voting in its initial state. A10
...              disallows closing, so that channel remains in its initial state.
...
...              | Setting | Levels |
...              | revote limit (num_allowed_revotes) | 1 ballot, 0 = no limit |
...              | online channel (voting_channels.online) | true, false |
...              | grace period (grace_period_policy) | no-grace-period, grace-period-without-alert |
...              | voting period end (voting_period_end) | allowed, disallowed |
...              | initialization report (initialization_report_policy) | not-required, required |
Resource         access-family.resource
Test Template    Access row
Test Teardown    Remove the local fixture and CLI session
Test Tags        lane-stack    layer:service-behaviour    family:access    scope:election    scope:election.presentation    scope:voting_channels

*** Test Cases ***    LIMIT    ONLINE    GRACE    PERIOD END    REPORT    OPENING    ALICE    BOB    CLOSING    CAROL    STORED
A1 One ballot, online, no grace: the change to Bob is refused, the late ballot finds voting closed, one ballot stored
    1    true    no-grace-period    allowed    not-required
    ...    accepted    accepted    refused for the revote limit    accepted    refused, voting closed    1

A2 No revote limit: the change to Bob is accepted, the late ballot still finds voting closed, two ballots stored
    0    true    no-grace-period    allowed    not-required
    ...    accepted    accepted    accepted    accepted    refused, voting closed    2

A3 Online channel disabled: every ballot is refused before any limit applies
    1    false    no-grace-period    allowed    not-required
    ...    accepted    refused, online channel disabled    refused, online channel disabled    accepted    refused, online channel disabled    0

A4 Grace period with one ballot: the late ballot passes the close but meets the revote limit
    1    true    grace-period-without-alert    allowed    not-required
    ...    accepted    accepted    refused for the revote limit    accepted    refused for the revote limit    1

A5 Closing disallowed: the election stays open and the late ballot meets the revote limit
    1    true    no-grace-period    disallowed    not-required
    ...    accepted    accepted    refused for the revote limit    refused    refused for the revote limit    1

A6 A missing initialization report blocks opening, but the administrator can still close voting
    [Tags]    product:ovcs
    1    true    no-grace-period    allowed    required
    ...    refused    refused, voting not started    refused, voting not started    accepted    refused, voting closed    0

A6 Initialization report required and missing: voting never opens
    [Tags]    product:release-10.1
    1    true    no-grace-period    allowed    required
    ...    refused    refused, voting not started    refused, voting not started    refused    refused, voting not started    0

A7 Grace period without a revote limit: Carol is accepted after the close, three ballots stored
    0    true    grace-period-without-alert    allowed    not-required
    ...    accepted    accepted    accepted    accepted    accepted    3

A8 No revote limit but the online channel disabled: the channel still refuses every ballot
    0    false    no-grace-period    allowed    not-required
    ...    accepted    refused, online channel disabled    refused, online channel disabled    accepted    refused, online channel disabled    0

A9 Grace period and closing disallowed: the election stays open and the revote limit decides
    1    true    grace-period-without-alert    disallowed    not-required
    ...    accepted    accepted    refused for the revote limit    refused    refused for the revote limit    1

A10 Everything restrictive but the revote limit: the channel refuses and voting never opens
    0    false    grace-period-without-alert    disallowed    required
    ...    refused    refused, online channel disabled    refused, online channel disabled    refused    refused, online channel disabled    0
