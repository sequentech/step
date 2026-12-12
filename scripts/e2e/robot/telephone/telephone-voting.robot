# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Opt-in: telephone voters call the pinned Beyond IVR simulator (Beyond's ivr-cli, dev
...              bundle), which signs them in through the event realm's ivr-voting client and casts
...              through harvest, so their ballots are telephone ballots. The calls are placed by the
...              public telephone load test driver (step-cli scripts/run_telephone_load_test.py) with
...              the operator's ivr-cli; no client is substituted. Outside the battery, in no default
...              lane, shard or coverage account; see README.md for how to run it and for its status.
Library          ../battery/common/BatteryElection.py
Library          TelephoneVoting.py
Test Setup       The operator has supplied the pinned Beyond telephone simulator
Test Teardown    Remove the local fixture and CLI session
Test Timeout     30 minutes
Test Tags        opt-in-telephone    scope:voting_channels

*** Keywords ***
An election offered by telephone, in which each voter chooses one of Alice, Bob and Carol
    A synthetic election event with 1 eligible voters
    The election setting "voting_channels" is {"online": true, "kiosk": false, "telephone": true, "paper": false, "early_voting": false}
    The contest setting "min_votes" is 1
    The contest setting "max_votes" is 1
    The contest setting "presentation.candidates_order" is "alphabetical"
    The event carries the public telephone fixture's IVR configuration

*** Test Cases ***
Telephone calls cast only while telephone voting is open, and the tally counts each call's choice
    Given an election offered by telephone, in which each voter chooses one of Alice, Bob and Carol
    When the administrator imports the election event
    And 3 telephone voters with a date of birth and a PIN join the census
    And the administrator prepares the election and opens online voting
    And the ivr-service client should read the election event
    And telephone voter 1 calls to choose Alice and is turned away before the ballot locator
    Then the event should store 0 ballots, each cast through the TELEPHONE channel
    When the administrator opens telephone voting
    And telephone voter 1 calls and chooses Alice
    And telephone voter 2 calls and chooses Alice
    And telephone voter 3 calls and chooses Bob
    Then the event should store 3 ballots, each cast through the TELEPHONE channel
    When the administrator closes telephone voting
    And the administrator closes voting and completes the tally
    Then the candidate totals should be    Alice=2    Bob=1    Carol=0
