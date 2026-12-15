# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Trustee key ceremonies as the administrator starts them with step-cli.
...
...              The isolated stack has two trustees (OVCS: native trustees; release 10.1: Braid
...              trustees). What the product stored is read back from
...              sequent_backend.keys_ceremony. The refusals come from
...              packages/windmill/src/domain/keys_ceremony.rs:70-115; harvest answers them in plain text
...              (packages/harvest/src/routes/keys_ceremony.rs:606-616), which Hasura does not pass on, so
...              each refusal is asserted with the stored ceremonies it leaves. The ceremony policy
...              (packages/windmill/src/domain/keys_ceremony.rs:139-147) decides whether the ceremony
...              completes once the trustees derive the joint key or waits for each trustee's custody
...              proof; publication needs a completed ceremony
...              (packages/windmill/src/services/ballot_styles/ballot_publication.rs:638-650).
...              The custody-proof wait needs the OVCS manual ceremony with native trustees:
...              product:ovcs. Release 10.1 publishes the ceremony's joint public key itself
...              (windmill services/ballot_styles/ballot_style.rs:176-185), so "encrypts to the
...              started key ceremony" compares that key there.
Library          TallyStack.py
Test Setup       An imported mayoral election
Test Teardown    Archive the election event and remove the local fixture
Test Timeout     20 minutes
Test Tags        lane-stack    scope:keys_ceremony

*** Test Cases ***
The stored event-wide automatic key ceremony keeps its name, threshold, trustees and policy and completes
    [Tags]    layer:service-behaviour
    When the administrator starts an event-wide automatic key ceremony named "Mayoral keys" with threshold 2
    Then the key ceremony should be started
    And the stored key ceremony has    name=Mayoral keys    threshold=2    trustees=2
    ...    policy=automated-ceremonies    event-wide=True    permission labels=[]
    And the key ceremony completes
    And every trustee of the key ceremony derived the joint public key
    When the administrator publishes the ballot
    Then the ballot style published for North encrypts to the started key ceremony

The stored key ceremony started without the automatic option keeps the manual policy
    [Tags]    layer:service-behaviour
    When the administrator starts an event-wide manual key ceremony named "Manual keys" with threshold 2
    Then the key ceremony should be started
    And the stored key ceremony has    policy=manual-ceremonies    event-wide=True

A manual key ceremony waits for the trustees' custody proofs and the ballot cannot be published meanwhile
    [Tags]    product:ovcs    layer:service-behaviour
    When the administrator starts an event-wide manual key ceremony named "Manual keys" with threshold 2
    And the trustees derive the joint public key of the manual key ceremony
    Then the manual key ceremony waits for the trustees' custody proofs
    When the administrator tries to publish the ballot
    Then the last request should be refused mentioning "must complete before ballot publication"
    And no ballot style is published

The stored key ceremony for one election is not marked event-wide
    [Tags]    layer:service-behaviour
    When the administrator starts an election automatic key ceremony named "Mayor only" with threshold 2
    Then the key ceremony should be started
    And the stored key ceremony has    name=Mayor only    event-wide=False

The key ceremony for one election completes and its election's ballot is published to its key
    [Tags]    layer:service-behaviour
    When the administrator starts an election automatic key ceremony named "Mayor only" with threshold 2
    Then the key ceremony completes
    When the administrator publishes the ballot
    Then the ballot style published for North encrypts to the started key ceremony

Starting the key ceremony with threshold 1 instead of 2 is refused and stores no ceremony
    [Tags]    expected-refusal    layer:expected-refusal
    When the administrator starts an event-wide automatic key ceremony named "Mayoral keys" with threshold 1
    Then step-cli should report "Failed to start Keys Ceremony" from a refusal answered in plain text
    And the event has 0 stored key ceremonies

Starting the key ceremony with threshold 3 instead of 2 is refused and stores no ceremony
    [Tags]    expected-refusal    layer:expected-refusal
    When the administrator starts an event-wide automatic key ceremony named "Mayoral keys" with threshold 3
    Then step-cli should report "Failed to start Keys Ceremony" from a refusal answered in plain text
    And the event has 0 stored key ceremonies

The service refuses a second event-wide key ceremony and keeps only the first
    [Tags]    expected-refusal    layer:expected-refusal
    Given the administrator starts an event-wide automatic key ceremony named "First" with threshold 2
    And the key ceremony should be started
    When the administrator starts an event-wide automatic key ceremony named "Second" with threshold 2
    Then step-cli should report "Failed to start Keys Ceremony" from a refusal answered in plain text
    And the event has 1 stored key ceremonies

*** Keywords ***
An imported mayoral election
    A synthetic mayoral election counted by plurality-at-large
    The areas North and South stand side by side
    The administrator imports the election event
