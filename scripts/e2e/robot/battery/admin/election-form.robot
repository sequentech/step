# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    An administrator edits the election's Data form in the OVCS admin portal
...              (admin-portal src/resources/Election/ElectionDataForm.tsx), in a real browser: reaches it through the sidebar's event tree, chooses a value with the
...              form's own control, saves, leaves the form and opens it again, sees the value, then
...              publishes and the product's ballot style carries it.
Resource         admin-forms.resource
Test Teardown    Close the admin session and remove the event
Suite Teardown   The sign-in code step is back to its normal mode
Test Timeout     10 minutes
Test Tags        lane-browser    layer:admin-authoring    scope:election.presentation

*** Keywords ***
The administrator chooses the audit button placement in the form
    [Arguments]    ${start}    ${value}
    Given the election event is imported with election setting "presentation.audit_button_cfg" as "${start}"
    When the administrator opens the election data form
    And the administrator chooses "${value}" for "presentation.audit_button_cfg"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show "${value}" for "presentation.audit_button_cfg"
    And the stored election setting "presentation.audit_button_cfg" should be "${value}"
    When the administrator publishes the ballot
    Then the published ballot style setting "election_presentation.audit_button_cfg" should be "${value}"

The administrator switches the cast confirmation in the form
    [Arguments]    ${start}    ${state}    ${value}
    Given the election event is imported with election setting "presentation.cast_vote_confirm" as ${start}
    When the administrator opens the election data form
    And the administrator turns "presentation.cast_vote_confirm" ${state}
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the switch "presentation.cast_vote_confirm" should be ${state}
    And the stored election setting "presentation.cast_vote_confirm" should be ${value}
    When the administrator publishes the ballot
    Then the published ballot style setting "election_presentation.cast_vote_confirm" should be ${value}

*** Test Cases ***
The administrator turns on the cast confirmation in the election form
    [Tags]    pr
    [Template]    The administrator switches the cast confirmation in the form
    false    on    true

The administrator turns off the cast confirmation in the election form
    [Tags]    nightly
    [Template]    The administrator switches the cast confirmation in the form
    true    off    false

The administrator shows the audit button in the election form
    [Tags]    nightly
    [Template]    The administrator chooses the audit button placement in the form
    not-show    show

The administrator hides the audit button in the election form
    [Tags]    pr
    [Template]    The administrator chooses the audit button placement in the form
    show    not-show

The administrator moves the audit button into help in the election form
    [Tags]    nightly
    [Template]    The administrator chooses the audit button placement in the form
    show    show-in-help

The administrator sets the election's time zone in the election form
    [Documentation]    OVCS offers the event's configured zones in the Language, Date and Time
    ...                section (ElectionDataForm.tsx:655-700, components/timezones/ElectionTimeZoneInput.tsx).
    [Tags]    nightly    product:ovcs
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.timezones" is {"configured": ["Europe/Madrid", "Asia/Tokyo"], "primary": "Europe/Madrid", "logs": "election"}
    And the fixture leaves out the election setting "presentation.timezone"
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the election data form
    And the administrator opens the "Language, Date and Time" section
    And the administrator picks the time zone Asia/Tokyo in "Timezone"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    And the administrator opens the "Language, Date and Time" section
    Then the time zone field "Timezone" should show Asia/Tokyo
    And the stored election setting "presentation.timezone" should be "Asia/Tokyo"

The administrator changes the election's voting screen settings in one save
    [Documentation]    Each setting is changed with the control the election form binds to it
    ...                (ElectionDataForm.tsx:756-760, :862-875, :898-903, :930-960, :962-997). The
    ...                decline and blank ballot policies are offered only when the event encrypts
    ...                contests together (:587-593).
    [Tags]    nightly
    Given a synthetic election event with 1 eligible voters
    And apply fixture settings    event.presentation.contest_encryption_policy=multiple-contests
    ...    election.presentation.contests_order=custom
    ...    election.presentation.cast_vote_gold_level=no-gold-level
    ...    election.presentation.start_screen_title_policy=election
    ...    election.presentation.initialization_report_policy=not-required
    ...    election.presentation.grace_period_policy=grace-period-without-alert
    ...    election.status.allow_tally=allowed
    ...    election.presentation.security_confirmation_policy=mandatory
    ...    election.presentation.consolidated_report_policy=do-not-generate
    ...    election.presentation.decline_to_vote_policy=enabled
    ...    election.presentation.blank_ballots_policy=disabled
    ...    election.presentation.voting_screen_back_policy=election-selection-screen
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the election data form
    And the administrator sets in the form    presentation.contests_order=random
    ...    presentation.cast_vote_gold_level=gold-level
    ...    presentation.start_screen_title_policy=election-event
    ...    presentation.initialization_report_policy=required
    ...    presentation.grace_period_policy=no-grace-period
    ...    status.allow_tally=disallowed
    ...    presentation.security_confirmation_policy=none
    ...    presentation.consolidated_report_policy=generate
    ...    presentation.decline_to_vote_policy=disabled
    ...    presentation.blank_ballots_policy=enabled
    ...    presentation.voting_screen_back_policy=start-screen
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show the settings    presentation.contests_order=random
    ...    presentation.cast_vote_gold_level=gold-level
    ...    presentation.start_screen_title_policy=election-event
    ...    presentation.initialization_report_policy=required
    ...    presentation.grace_period_policy=no-grace-period
    ...    status.allow_tally=disallowed
    ...    presentation.security_confirmation_policy=none
    ...    presentation.consolidated_report_policy=generate
    ...    presentation.decline_to_vote_policy=disabled
    ...    presentation.blank_ballots_policy=enabled
    ...    presentation.voting_screen_back_policy=start-screen
    And the stored election settings should be    presentation.contests_order="random"
    ...    presentation.cast_vote_gold_level="gold-level"
    ...    presentation.start_screen_title_policy="election-event"
    ...    presentation.initialization_report_policy="required"
    ...    presentation.grace_period_policy="no-grace-period"
    ...    status.allow_tally="disallowed"
    ...    presentation.security_confirmation_policy="none"
    ...    presentation.consolidated_report_policy="generate"
    ...    presentation.decline_to_vote_policy="disabled"
    ...    presentation.blank_ballots_policy="enabled"
    ...    presentation.voting_screen_back_policy="start-screen"

The administrator changes the election's voting screen settings back in one save
    [Documentation]    The opposite values of the previous case, from those values.
    [Tags]    nightly
    Given a synthetic election event with 1 eligible voters
    And apply fixture settings    event.presentation.contest_encryption_policy=multiple-contests
    ...    election.presentation.contests_order=random
    ...    election.presentation.cast_vote_gold_level=gold-level
    ...    election.presentation.start_screen_title_policy=election-event
    ...    election.presentation.initialization_report_policy=required
    ...    election.presentation.grace_period_policy=no-grace-period
    ...    election.status.allow_tally=disallowed
    ...    election.presentation.security_confirmation_policy=none
    ...    election.presentation.consolidated_report_policy=generate
    ...    election.presentation.decline_to_vote_policy=disabled
    ...    election.presentation.blank_ballots_policy=enabled
    ...    election.presentation.voting_screen_back_policy=start-screen
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the election data form
    And the administrator sets in the form    presentation.contests_order=alphabetical
    ...    presentation.cast_vote_gold_level=no-gold-level
    ...    presentation.start_screen_title_policy=election
    ...    presentation.initialization_report_policy=not-required
    ...    presentation.grace_period_policy=grace-period-without-alert
    ...    status.allow_tally=requires-voting-period-end
    ...    presentation.security_confirmation_policy=mandatory
    ...    presentation.consolidated_report_policy=do-not-generate
    ...    presentation.decline_to_vote_policy=enabled
    ...    presentation.blank_ballots_policy=disabled
    ...    presentation.voting_screen_back_policy=election-selection-screen
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show the settings    presentation.contests_order=alphabetical
    ...    presentation.cast_vote_gold_level=no-gold-level
    ...    presentation.start_screen_title_policy=election
    ...    presentation.initialization_report_policy=not-required
    ...    presentation.grace_period_policy=grace-period-without-alert
    ...    status.allow_tally=requires-voting-period-end
    ...    presentation.security_confirmation_policy=mandatory
    ...    presentation.consolidated_report_policy=do-not-generate
    ...    presentation.decline_to_vote_policy=enabled
    ...    presentation.blank_ballots_policy=disabled
    ...    presentation.voting_screen_back_policy=election-selection-screen
    And the stored election settings should be    presentation.contests_order="alphabetical"
    ...    presentation.cast_vote_gold_level="no-gold-level"
    ...    presentation.start_screen_title_policy="election"
    ...    presentation.initialization_report_policy="not-required"
    ...    presentation.grace_period_policy="grace-period-without-alert"
    ...    status.allow_tally="requires-voting-period-end"
    ...    presentation.security_confirmation_policy="mandatory"
    ...    presentation.consolidated_report_policy="do-not-generate"
    ...    presentation.decline_to_vote_policy="enabled"
    ...    presentation.blank_ballots_policy="disabled"
    ...    presentation.voting_screen_back_policy="election-selection-screen"

The administrator sets the custom contest order and allows the tally in the election form
    [Tags]    nightly
    Given a synthetic election event with 1 eligible voters
    And apply fixture settings    election.presentation.contests_order=alphabetical
    ...    election.status.allow_tally=disallowed
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the election data form
    And the administrator sets in the form    presentation.contests_order=custom    status.allow_tally=allowed
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show the settings    presentation.contests_order=custom    status.allow_tally=allowed
    And the stored election settings should be    presentation.contests_order="custom"    status.allow_tally="allowed"

The administrator offers every voting channel in the election form
    [Documentation]    The election form draws a switch for each channel its record lists
    ...                (Election/ElectionDataForm.tsx:356-369, :702-724).
    [Tags]    nightly    scope:voting_channels
    Given a synthetic election event with 1 eligible voters
    And the event setting "voting_channels" is {"online":true,"kiosk":true,"telephone":true,"paper":true,"early_voting":false}
    And apply fixture settings    election.voting_channels={"online": false, "kiosk": false, "telephone": false, "paper": false, "early_voting": false}
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the election data form
    And the administrator sets in the form    voting_channels[online]=true
    ...    voting_channels[kiosk]=true
    ...    voting_channels[telephone]=true
    ...    voting_channels[paper]=true
    ...    voting_channels[early_voting]=true
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show the settings    voting_channels[online]=true
    ...    voting_channels[kiosk]=true
    ...    voting_channels[telephone]=true
    ...    voting_channels[paper]=true
    ...    voting_channels[early_voting]=true
    And the stored election settings should be    voting_channels.online=true
    ...    voting_channels.kiosk=true
    ...    voting_channels.telephone=true
    ...    voting_channels.paper=true
    ...    voting_channels.early_voting=true

The administrator withdraws every voting channel in the election form
    [Documentation]    The election form draws a switch for each channel its record lists
    ...                (Election/ElectionDataForm.tsx:356-369, :702-724).
    [Tags]    nightly    scope:voting_channels
    Given a synthetic election event with 1 eligible voters
    And the event setting "voting_channels" is {"online":true,"kiosk":true,"telephone":true,"paper":true,"early_voting":false}
    And apply fixture settings    election.voting_channels={"online": true, "kiosk": true, "telephone": true, "paper": true, "early_voting": true}
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the election data form
    And the administrator sets in the form    voting_channels[online]=false
    ...    voting_channels[kiosk]=false
    ...    voting_channels[telephone]=false
    ...    voting_channels[paper]=false
    ...    voting_channels[early_voting]=false
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show the settings    voting_channels[online]=false
    ...    voting_channels[kiosk]=false
    ...    voting_channels[telephone]=false
    ...    voting_channels[paper]=false
    ...    voting_channels[early_voting]=false
    And the stored election settings should be    voting_channels.online=false
    ...    voting_channels.kiosk=false
    ...    voting_channels.telephone=false
    ...    voting_channels.paper=false
    ...    voting_channels.early_voting=false

The administrator writes the election's identifiers, revotes and grace seconds in the election form
    [Documentation]    Text and number fields of the election form (Election/ElectionDataForm.tsx:642-646, :856-886,
    ...                :935-940), saved once. The external id is editable while the election has none (:645).
    [Tags]    nightly
    Given a synthetic election event with 1 eligible voters
    And apply fixture settings    election.external_id=null
    ...    election.num_allowed_revotes=1
    ...    election.presentation.grace_period_policy=grace-period-without-alert
    ...    election.presentation.grace_period_secs=60
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the election data form
    And the administrator writes "robot-election-external-1" in "external_id"
    And the administrator writes "3" in "num_allowed_revotes"
    And the administrator writes "300" in "presentation.grace_period_secs"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show "robot-election-external-1" for "external_id"
    And the form should show "3" for "num_allowed_revotes"
    And the form should show "300" for "presentation.grace_period_secs"
    And the stored election setting "external_id" should be "robot-election-external-1"
    And the stored election setting "num_allowed_revotes" should be 3
    And the stored election setting "presentation.grace_period_secs" should be 300


An administrator cannot assign an election permission label they do not hold
    [Documentation]    The stack administrator may edit the label but holds none. Hasura checks the
    ...                new label against the administrator's labels before writing the election.
    [Tags]    nightly    scope:election    -layer:admin-authoring    layer:expected-refusal    expected-refusal
    Given a synthetic election event with 1 eligible voters
    And the election setting "permission_label" is null
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the election data form
    And the administrator writes "robot-permission" in "permission_label"
    Then the form should show "robot-permission" for "permission_label"
    And saving the election with this label should be refused for lack of permission
    And the stored election setting "permission_label" should be null
