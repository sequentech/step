# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Event and candidate record fields carried into the tally results database.
...
...              A completed tally writes the stored event and candidate rows into a SQLite
...              results database (sequent-core sqlite/election_event.rs:43-47 and
...              sqlite/candidate.rs:46-50, called from windmill services/ceremonies/velvet_tally.rs:987-1100),
...              which post_tally uploads as results-<id>.db (windmill tasks/post_tally.rs:393-435).
...              Configured event T of configured-events.json is imported, voted and tallied once
...              per run; each case downloads that database and compares one stored value with
...              its copy. These are storage contracts: the export copies the value, and no
...              service decides anything with it.
Library          ../common/BatteryElection.py
Library          EventContracts.py
Test Template    The tally results database carries the stored setting
Test Timeout     30 minutes
Test Tags        lane-stack    contract    layer:import-persistence-publication-contract

*** Test Cases ***
The event description is carried into the tally results database
    [Tags]    scope:event
    event    description

The event labels are carried into the tally results database
    [Tags]    scope:event
    event    labels

The event encryption protocol is carried into the tally results database
    [Tags]    scope:event
    event    encryption_protocol

The event audit flag is carried into the tally results database
    [Tags]    scope:event
    event    is_audit

The event audit link is carried into the tally results database
    [Tags]    scope:event
    event    audit_election_event_id

The candidate image reference is carried into the tally results database
    [Tags]    scope:candidate
    candidate Alice    image_document_id

The candidate visibility flag is carried into the tally results database
    [Tags]    scope:candidate
    candidate Alice    is_public

The candidate labels are carried into the tally results database
    [Tags]    scope:candidate
    candidate Alice    labels

The candidate IVR annotation is carried into the tally results database
    [Tags]    scope:candidate.annotations
    candidate Alice    annotations.ivr:i18n

The candidate links are carried into the tally results database
    [Tags]    scope:candidate.presentation
    candidate Alice    presentation.urls

*** Keywords ***
The tally results database carries the stored setting
    [Arguments]    ${owner}    ${setting}
    Then in event T the tally results database should carry the stored ${owner} setting "${setting}"
