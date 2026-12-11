# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Election settings on the release stack: what import stores, which values
...              import refuses, and the settings that decide whether voting may open, the
...              tally may start and the ballot may be published again.
...
...              Read-back cases are an import and persistence contract: the value authored
...              in the import file is read from the stored election row. They do not show
...              voter-facing behaviour. They read the named configurations of
...              stack-events.json, each imported once per run.
Library          ../common/BatteryElection.py
Library          ElectionStack.py
Test Teardown    Remove the local fixture and CLI session
Test Timeout     10 minutes
Test Tags        lane-stack

*** Test Cases ***
Import stores the election's labels, annotations, EML and permission label
    [Tags]    scope:election    field:labels    field:annotations    field:eml    field:permission_label    layer:import-persistence-publication-contract
    Given the configured election event election-north is imported
    Then the stored election setting "labels" should be {"district": "north"}
    And the stored election setting "annotations" should be {"ivr:i18n": "{\\"fr\\":{\\"name\\":\\"Conseil\\"}}", "note": "synthetic"}
    And the stored election setting "eml" should be "<EML>synthetic</EML>"
    And the stored election setting "permission_label" should be "north-team"

Import stores the election IVR translation annotation as text
    [Tags]    scope:election.annotations    field:ivr:i18n    layer:import-persistence-publication-contract
    Given the configured election event election-south is imported
    Then the stored election setting "annotations" should be {"ivr:i18n": "{\\"en\\":{}}"}

Import stores the election description, external id and image reference
    [Tags]    scope:election    field:description    field:external_id    field:image_document_id    layer:import-persistence-publication-contract
    Given the configured election event election-north is imported
    Then the stored election setting "description" should be "Two councillors for the north"
    And the stored election setting "image_document_id" should be "council-banner"
    And the stored election setting "external_id" should be "north-council-2026"

Import stores consolidated ballot encoding switched on
    [Tags]    scope:election    field:is_consolidated_ballot_encoding    value:true    layer:import-persistence-publication-contract
    Given the configured election event election-north is imported
    Then the stored election setting "is_consolidated_ballot_encoding" should be true

Import stores consolidated ballot encoding switched off
    [Tags]    scope:election    field:is_consolidated_ballot_encoding    value:false    layer:import-persistence-publication-contract
    Given the configured election event election-south is imported
    Then the stored election setting "is_consolidated_ballot_encoding" should be false

Import stores the spoil ballot option switched on
    [Tags]    scope:election    field:spoil_ballot_option    value:true    layer:import-persistence-publication-contract
    Given the configured election event election-north is imported
    Then the stored election setting "spoil_ballot_option" should be true

Import stores the spoil ballot option switched off
    [Tags]    scope:election    field:spoil_ballot_option    value:false    layer:import-persistence-publication-contract
    Given the configured election event election-south is imported
    Then the stored election setting "spoil_ballot_option" should be false

Import stores a kiosk election
    [Tags]    scope:election    field:is_kiosk    value:true    layer:import-persistence-publication-contract
    Given the configured election event election-north is imported
    Then the stored election setting "is_kiosk" should be true

Import stores an election that is not a kiosk election
    [Tags]    scope:election    field:is_kiosk    value:false    layer:import-persistence-publication-contract
    Given the configured election event election-south is imported
    Then the stored election setting "is_kiosk" should be false

Import stores the receipt channels of the election
    [Tags]    scope:election    field:receipts    layer:import-persistence-publication-contract
    Given the configured election event election-north is imported
    Then the stored election setting "receipts" should be {"SMS": {"allowed": false, "template": null}, "EMAIL": {"allowed": true, "template": "Your ballot was received"}, "DOCUMENT": {"allowed": false, "template": null}}

Import stores the election's voting channels
    [Tags]    scope:election    field:voting_channels    layer:import-persistence-publication-contract
    Given the configured election event election-north is imported
    Then the stored election setting "voting_channels" should be {"online": true, "kiosk": true, "telephone": false, "early_voting": false}

Import refuses a keys ceremony reference that is not a UUID
    [Tags]    scope:election    field:keys_ceremony_id    layer:expected-refusal
    Given a synthetic election event with 1 eligible voters
    And the election setting "keys_ceremony_id" is "first-ceremony"
    Then importing the election event should be refused
    And the import refusal should report "Failed to create election event: Import election event task failed"
    And the failed import task should name the step "Error inserting election"
    And no election from this case's import file should be stored

Import accepts a keys ceremony reference that is a UUID and stores it under the event's own identifiers
    [Tags]    scope:election    field:keys_ceremony_id    layer:import-persistence-publication-contract
    Given a synthetic election event with 1 eligible voters
    And the election setting "keys_ceremony_id" is "6f1d2c3a-4b5e-4f60-8a71-92b3c4d5e6f7"
    And the election setting "annotations" is {"ceremony-reference": "6f1d2c3a-4b5e-4f60-8a71-92b3c4d5e6f7"}
    When the administrator imports the election event
    Then the stored keys ceremony reference should be the stored annotation "ceremony-reference", rewritten from 6f1d2c3a-4b5e-4f60-8a71-92b3c4d5e6f7 as a new UUID

Import refuses an unknown election presentation policy
    [Tags]    scope:election.presentation    field:audit_button_cfg    layer:expected-refusal
    Given a synthetic election event with 1 eligible voters
    And the election setting "presentation.audit_button_cfg" is "sometimes"
    Then importing the election event should be refused
    And the import refusal should report "Failed to create election event: Import election event task failed"
    And the failed import task should name the step "Error inserting election"
    And no election from this case's import file should be stored

Import accepts a known election presentation policy
    [Tags]    scope:election.presentation    field:audit_button_cfg    value:show    layer:import-persistence-publication-contract
    Given a synthetic election event with 1 eligible voters
    And the election setting "presentation.audit_button_cfg" is "show"
    When the administrator imports the election event
    Then the stored election setting "presentation.audit_button_cfg" should be "show"

Import keeps the tally permission allowed
    [Tags]    scope:election.status    field:allow_tally    value:allowed    layer:import-persistence-publication-contract
    Given the configured election event election-north is imported
    Then the stored election setting "status.allow_tally" should be "allowed"

Import keeps the tally permission disallowed
    [Tags]    scope:election.status    field:allow_tally    value:disallowed    layer:import-persistence-publication-contract
    Given the configured election event election-south is imported
    Then the stored election setting "status.allow_tally" should be "disallowed"

Import keeps the tally permission that waits for the voting period to end
    [Tags]    scope:election.status    field:allow_tally    value:requires-voting-period-end    layer:import-persistence-publication-contract
    Given the configured election event election-east is imported
    Then the stored election setting "status.allow_tally" should be "requires-voting-period-end"

A tally is refused when the election disallows tallying
    [Tags]    scope:election.status    field:allow_tally    value:disallowed    layer:service-behaviour
    Given a synthetic election event with 1 eligible voters
    And the election setting "status.allow_tally" is "disallowed"
    And the administrator imports the election event
    And the administrator prepares the election and opens online voting
    And voter 1 casts a ballot for Alice
    And the administrator sets online voting to CLOSED
    When the administrator tries to start the tally
    Then the refusal should mention "tallying is disabled by its configuration"

A tally is refused while voting is open when it must wait for the voting period to end
    [Tags]    scope:election.status    field:allow_tally    value:requires-voting-period-end    layer:service-behaviour
    Given a synthetic election event with 1 eligible voters
    And the election setting "status.allow_tally" is "requires-voting-period-end"
    And the administrator imports the election event
    And the administrator prepares the election and opens online voting
    And voter 1 casts a ballot for Alice
    When the administrator tries to start the tally
    Then the refusal should mention "end its voting period and stop all active voting channels before tallying"

A tally that waits for the voting period to end runs once voting is closed
    [Tags]    scope:election.status    field:allow_tally    value:requires-voting-period-end    layer:tally-behaviour
    Given a synthetic election event with 1 eligible voters
    And the election setting "status.allow_tally" is "requires-voting-period-end"
    And the administrator imports the election event
    And the administrator prepares the election and opens online voting
    And voter 1 casts a ballot for Alice
    When the administrator closes voting and completes the tally
    Then the candidate totals should be    Alice=1    Bob=0    Carol=0

Opening voting is refused while a required initialization report is missing
    [Tags]    scope:election.presentation    field:initialization_report_policy    value:required    layer:service-behaviour
    Given a synthetic election event with 1 eligible voters
    And the election setting "presentation.initialization_report_policy" is "required"
    And the administrator imports the election event
    And the trustees complete the automatic key ceremony
    And the administrator publishes the ballot
    When the administrator tries to set online voting of the election to OPEN
    Then the status change should be refused
    And the stored online voting status of the election should be NOT_STARTED

Opening voting is accepted when no initialization report is required
    [Tags]    scope:election.presentation    field:initialization_report_policy    value:not-required    layer:service-behaviour
    Given a synthetic election event with 1 eligible voters
    And the election setting "presentation.initialization_report_policy" is "not-required"
    And the administrator imports the election event
    And the trustees complete the automatic key ceremony
    And the administrator publishes the ballot
    When the administrator tries to set online voting of the election to OPEN
    Then the status change should be accepted
    And the stored online voting status of the election should be OPEN

The published results carry the election's own style sheet
    [Tags]    scope:election.presentation    field:css    layer:import-persistence-publication-contract
    [Timeout]    25 minutes
    Given a synthetic election event with 1 eligible voters
    And the election setting "presentation.css" is ".battery-results { --battery-election-css: 1; }"
    And the administrator imports the election event
    And the administrator prepares the election and opens online voting
    And voter 1 casts a ballot for Alice
    And the administrator closes voting and completes the tally
    When the administrator publishes the tally results on the results website
    Then the published results should style the election with ".battery-results { --battery-election-css: 1; }"

The published results carry no style sheet for an election without one
    [Tags]    scope:election.presentation    field:css    layer:import-persistence-publication-contract
    [Timeout]    25 minutes
    Given a synthetic election event with 1 eligible voters
    And the fixture leaves out the election setting "presentation.css"
    And the administrator imports the election event
    And the administrator prepares the election and opens online voting
    And voter 1 casts a ballot for Alice
    And the administrator closes voting and completes the tally
    When the administrator publishes the tally results on the results website
    Then the published results should give the election no style sheet and no "--battery-election-css"

Closing voting is refused when ending the voting period is disallowed
    [Tags]    scope:election.presentation    field:voting_period_end    value:disallowed    layer:service-behaviour
    Given a synthetic election event with 1 eligible voters
    And the election setting "presentation.voting_period_end" is "disallowed"
    And the administrator imports the election event
    And the administrator prepares the election and opens online voting
    When the administrator tries to set online voting of the election to CLOSED
    Then the status change should be refused
    And the stored online voting status of the election should be OPEN

Closing voting is accepted when ending the voting period is allowed
    [Tags]    scope:election.presentation    field:voting_period_end    value:allowed    layer:service-behaviour
    Given a synthetic election event with 1 eligible voters
    And the election setting "presentation.voting_period_end" is "allowed"
    And the administrator imports the election event
    And the administrator prepares the election and opens online voting
    When the administrator tries to set online voting of the election to CLOSED
    Then the status change should be accepted
    And the stored online voting status of the election should be CLOSED

Import stores the slate configuration as election annotation text
    [Tags]    scope:election.annotations.sequent.slates    field:slates    layer:import-persistence-publication-contract
    Given the configured election event election-east is imported
    Then the stored slate configuration should list slates blue and green

Import refuses a slate configuration that names a candidate twice
    [Tags]    scope:slate    field:members    layer:expected-refusal
    Given a synthetic election event with 1 eligible voters
    And the election slate configuration is    {"version": 1, "slates": [{"id": "blue", "name": {"en": "Blue team"}, "members": {"{contest}": ["{Alice}"]}}, {"id": "green", "name": {"en": "Green team"}, "members": {"{contest}": ["{Alice}"]}}]}
    Then importing the election event should be refused
    And the import refusal should report "Error checking import: Invalid slate configuration"
    And the import refusal should report "a candidate belongs to one slate at most"
    And no election from this case's import file should be stored

Publishing again is refused when a slate changed after voting started
    [Tags]    scope:election.annotations.sequent.slates    field:slates    layer:expected-refusal
    Given a synthetic election event with 1 eligible voters
    And the election slate configuration is    {"version": 1, "slates": [{"id": "blue", "name": {"en": "Blue team"}, "members": {"{contest}": ["{Alice}"]}}]}
    And the administrator imports the election event
    And the administrator prepares the election and opens online voting
    When the administrator stores a slate blue with only Bob
    And the administrator tries to publish the ballot again
    Then the refusal should mention "the slate configuration changed after voting started for this election"

A contest imported as acclaimed elects every eligible candidate without a vote
    [Tags]    scope:contest    field:is_acclaimed    value:true    layer:tally-behaviour
    [Timeout]    25 minutes
    Given a synthetic election event with 1 eligible voters
    And the contest setting "is_acclaimed" is true
    And the administrator imports the election event
    And the administrator prepares the election and opens online voting
    And the published ballot style setting "contests.0.is_acclaimed" should be true
    When the administrator closes voting and completes the tally
    Then the elected candidates should be exactly Alice, Bob and Carol
    And the candidate totals should be    Alice=0    Bob=0    Carol=0
    And the contest should report 0 eligible voters and 0 votes

A contest imported as not acclaimed elects by the votes cast
    [Tags]    scope:contest    field:is_acclaimed    value:false    layer:tally-behaviour
    [Timeout]    25 minutes
    Given a synthetic election event with 1 eligible voters
    And the contest setting "is_acclaimed" is false
    And the administrator imports the election event
    And the administrator prepares the election and opens online voting
    And the published ballot style setting "contests.0.is_acclaimed" should be false
    And voter 1 casts a ballot for Alice
    When the administrator closes voting and completes the tally
    Then the elected candidates should be exactly Alice
    And the candidate totals should be    Alice=1    Bob=0    Carol=0
    And the contest should report 1 eligible voters and 1 votes

Publishing again is refused when a contest becomes acclaimed after voting started
    [Tags]    scope:contest    field:is_acclaimed    layer:expected-refusal
    Given a synthetic election event with 1 eligible voters
    And the contest setting "is_acclaimed" is false
    And the administrator imports the election event
    And the administrator prepares the election and opens online voting
    When the administrator stores true as the contest's is_acclaimed
    And the administrator tries to publish the ballot again
    Then the refusal should mention "changed is_acclaimed from false to true after voting started"

Publishing again is accepted when the acclamation value is unchanged after voting started
    [Tags]    scope:contest    field:is_acclaimed    layer:import-persistence-publication-contract
    Given a synthetic election event with 1 eligible voters
    And the contest setting "is_acclaimed" is false
    And the administrator imports the election event
    And the administrator prepares the election and opens online voting
    When the administrator stores "Elect one councillor" as the contest's description
    And the administrator tries to publish the ballot again
    Then the status change outcome should be accepted
