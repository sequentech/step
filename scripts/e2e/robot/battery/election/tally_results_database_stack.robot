# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Election and contest columns carried into the tally results database.
...
...              A completed tally writes the stored event rows into a SQLite results
...              database (windmill services/ceremonies/velvet_tally.rs:987-1100, sequent-core
...              sqlite/election.rs:44-60 and sqlite/contests.rs:25-39), and post_tally uploads it
...              as results-<results_event_id>.db, recorded in the tally execution's
...              documents.sqlite (windmill tasks/post_tally.rs:393-435). Each case downloads
...              that database for the configured event tallied-north of stack-events.json,
...              imported, voted and tallied once per run, and compares one column with the
...              stored row. These are storage contracts: the export copies the value; no
...              service decides anything with it.
Library          ../common/BatteryElection.py
Library          ElectionStack.py
Test Teardown    Remove the local fixture and CLI session
Test Timeout     30 minutes
Test Tags        lane-stack

*** Test Cases ***
The election EML is carried into the tally results database
    [Tags]    scope:election    field:eml    layer:service-behaviour
    [Template]    The tally results database carries the stored setting
    election    eml

The election labels are carried into the tally results database
    [Tags]    scope:election    field:labels    layer:service-behaviour
    [Template]    The tally results database carries the stored setting
    election    labels

The election image reference is carried into the tally results database
    [Tags]    scope:election    field:image_document_id    layer:service-behaviour
    [Template]    The tally results database carries the stored setting
    election    image_document_id

The election IVR translation annotation is carried into the tally results database
    [Tags]    scope:election.annotations    field:ivr:i18n    layer:service-behaviour
    [Template]    The tally results database carries the stored setting
    election    annotations.ivr:i18n

The election receipt channels are carried into the tally results database
    [Tags]    scope:election    field:receipts    layer:service-behaviour
    [Template]    The tally results database carries the stored setting
    election    receipts

The election spoil ballot option is carried into the tally results database
    [Tags]    scope:election    field:spoil_ballot_option    layer:service-behaviour
    [Template]    The tally results database carries the stored setting
    election    spoil_ballot_option

The election consolidated ballot encoding flag is carried into the tally results database
    [Tags]    scope:election    field:is_consolidated_ballot_encoding    layer:service-behaviour
    [Template]    The tally results database carries the stored setting
    election    is_consolidated_ballot_encoding

The election kiosk flag is carried into the tally results database
    [Tags]    scope:election    field:is_kiosk    layer:service-behaviour
    [Template]    The tally results database carries the stored setting
    election    is_kiosk

A tally for an unrestricted election leaves its permission label empty
    [Documentation]    The paired permission test refuses a ceremony for an election with a label
    ...    that the administrator lacks. Only an unrestricted election can reach the tally here.
    [Tags]    scope:election    field:permission_label    layer:service-behaviour
    Given the configured election event tallied-north is imported and tallied
    Then the election should have a null permission label in both stores

The election external id is carried into the tally results database
    [Tags]    scope:election    field:external_id    layer:service-behaviour
    [Template]    The tally results database carries the stored setting
    election    external_id

The election presentation tally setting is carried into the tally results database
    [Tags]    scope:election.presentation    field:tally    layer:service-behaviour
    [Template]    The tally results database carries the stored setting
    election    presentation.tally

The election presentation init report setting is carried into the tally results database
    [Tags]    scope:election.presentation    field:init_report    layer:service-behaviour
    [Template]    The tally results database carries the stored setting
    election    presentation.init_report

The election voting period dates are carried into the tally results database
    [Tags]    scope:election.presentation    field:dates    layer:service-behaviour
    [Template]    The tally results database carries the stored setting
    election    presentation.dates

The election presentation initialization report key is carried into the tally results database
    [Tags]    scope:election.presentation    field:initialization_report_generated    layer:service-behaviour
    [Template]    The tally results database carries the stored setting
    election    presentation.initialization_report_generated

The election presentation grace period flag is carried into the tally results database
    [Tags]    scope:election.presentation    field:is_grace_priod    layer:service-behaviour
    [Template]    The tally results database carries the stored setting
    election    presentation.is_grace_priod

The election presentation manual start setting is carried into the tally results database
    [Tags]    scope:election.presentation    field:manual_start_voting_period    layer:service-behaviour
    [Template]    The tally results database carries the stored setting
    election    presentation.manual_start_voting_period

The contest active flag is carried into the tally results database
    [Tags]    scope:contest    field:is_active    layer:service-behaviour
    [Template]    The tally results database carries the stored setting
    contest    is_active

The contest encryption flag is carried into the tally results database
    [Tags]    scope:contest    field:is_encrypted    layer:service-behaviour
    [Template]    The tally results database carries the stored setting
    contest    is_encrypted

The contest conditions are carried into the tally results database
    [Tags]    scope:contest    field:conditions    layer:service-behaviour
    [Template]    The tally results database carries the stored setting
    contest    conditions

The contest labels are carried into the tally results database
    [Tags]    scope:contest    field:labels    layer:service-behaviour
    [Template]    The tally results database carries the stored setting
    contest    labels

The contest image reference is carried into the tally results database
    [Tags]    scope:contest    field:image_document_id    layer:service-behaviour
    [Template]    The tally results database carries the stored setting
    contest    image_document_id

The contest external id is carried into the tally results database
    [Tags]    scope:contest    field:external_id    layer:service-behaviour
    [Template]    The tally results database carries the stored setting
    contest    external_id

The contest IVR translation annotation is carried into the tally results database
    [Tags]    scope:contest.annotations    field:ivr:i18n    layer:service-behaviour
    [Template]    The tally results database carries the stored setting
    contest    annotations.ivr:i18n

*** Keywords ***
The tally results database carries the stored setting
    [Arguments]    ${owner}    ${path}
    Given the configured election event tallied-north is imported and tallied
    Then the tally results database should carry the stored ${owner} setting "${path}"
