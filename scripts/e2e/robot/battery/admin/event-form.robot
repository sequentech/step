# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    An administrator edits the election event's Data form in the OVCS admin portal
...              (admin-portal src/resources/ElectionEvent/EditElectionEventDataForm.tsx), in a
...              real browser: reaches it through the sidebar's event tree, changes a value with
...              the form's own control, saves, leaves the form and opens it again, sees the value,
...              and reads the stored event. Where the published ballot style carries the field
...              (sequent-core ElectionEventPresentation), it then publishes and reads it there.
...              Each case starts from a different stored value, so the save is a change.
Resource         admin-forms.resource
Test Teardown    Close the admin session and remove the event
Suite Teardown   The sign-in code step is back to its normal mode
Test Timeout     10 minutes
Test Tags        lane-browser    layer:admin-authoring    scope:event.presentation

*** Keywords ***
The administrator chooses an event policy in the form
    [Arguments]    ${setting}    ${start}    ${value}
    Given the election event is imported with event setting "presentation.${setting}" as "${start}"
    When the administrator opens the event data form
    And the administrator chooses "${value}" for "presentation.${setting}"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show "${value}" for "presentation.${setting}"
    And the stored event setting "presentation.${setting}" should be "${value}"
    When the administrator publishes the ballot
    Then the published ballot style setting "election_event_presentation.${setting}" should be "${value}"

The administrator switches an event setting in the form
    [Arguments]    ${setting}    ${start}    ${state}    ${value}
    Given the election event is imported with event setting "presentation.${setting}" as ${start}
    When the administrator opens the event data form
    And the administrator turns "presentation.${setting}" ${state}
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the switch "presentation.${setting}" should be ${state}
    And the stored event setting "presentation.${setting}" should be ${value}
    When the administrator publishes the ballot
    Then the published ballot style setting "election_event_presentation.${setting}" should be ${value}

The administrator chooses the receipts policy in the form
    [Documentation]    Stored read-back only: the ballot is not published here, because signed
    ...                receipts change what publication needs (the ballot box key).
    [Arguments]    ${start}    ${value}
    Given the election event is imported with event setting "presentation.receipts.policy" as "${start}"
    When the administrator opens the event data form
    And the administrator chooses "${value}" for "presentation.receipts.policy"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show "${value}" for "presentation.receipts.policy"
    And the stored event setting "presentation.receipts.policy" should be "${value}"

The administrator chooses the receipts check period in the form
    [Documentation]    The date is imported with the event and left as it is: the form shows it only
    ...                with "until-date" (EditElectionEventDataForm.tsx:2150-2172) and requires it there
    ...                (:740-748), so the save keeps the stored date.
    [Arguments]    ${start}    ${value}
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.receipts" is {"policy": "disabled", "checks_period_policy": "${start}", "checks_available_until": "2026-12-31T10:00:00.000Z"}
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the event data form
    And the administrator chooses "${value}" for "presentation.receipts.checks_period_policy"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show "${value}" for "presentation.receipts.checks_period_policy"
    And the stored event setting "presentation.receipts.checks_period_policy" should be "${value}"
    And the stored event setting "presentation.receipts.checks_available_until" should be "2026-12-31T10:00:00.000Z"

The administrator chooses the seal record policy in the form
    [Documentation]    The record policy is offered only with Seal at close (:2288-2322).
    [Arguments]    ${start}    ${value}
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.ballot_box_seal_policy" is "seal-at-close"
    And the event setting "presentation.ballot_box_seal_record_policy" is "${start}"
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the event data form
    And the administrator chooses "${value}" for "presentation.ballot_box_seal_record_policy"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show "${value}" for "presentation.ballot_box_seal_record_policy"
    And the stored event setting "presentation.ballot_box_seal_record_policy" should be "${value}"
    When the administrator publishes the ballot
    Then the published ballot style setting "election_event_presentation.ballot_box_seal_record_policy" should be "${value}"

The administrator picks the network data policy in the privacy section
    [Documentation]    The cards are enabled only for a pseudonymous event (PrivacySettings.tsx:238),
    ...                which the database accepts only with signed receipts and voter signatures
    ...                (migration 1792400000000_vote_privacy_identity, check_ballot_privacy_identity).
    [Arguments]    ${start}    ${value}
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.ballot_identity" is "pseudonym"
    And the event setting "presentation.voter_signing_policy" is "with-signature"
    And the event setting "presentation.receipts" is {"policy": "signed-by-ballot-box"}
    And the event setting "presentation.network_data_policy" is "${start}"
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the event data form
    And the administrator opens the "Privacy" section
    And the administrator picks "${value}" for "presentation.network_data_policy"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    And the administrator opens the "Privacy" section
    Then the form should have "${value}" picked for "presentation.network_data_policy"
    And the stored event setting "presentation.network_data_policy" should be "${value}"

The administrator picks the log times in the time zone settings
    [Arguments]    ${start}    ${value}
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.timezones" is {"configured": ["Europe/Madrid", "Asia/Tokyo"], "primary": "Europe/Madrid", "logs": "${start}"}
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the event data form
    And the administrator opens the "Language, Date and Time" section
    And the administrator picks "${value}" in the group labelled by "event-log-time-zone"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    And the administrator opens the "Language, Date and Time" section
    Then the form should have "${value}" picked in the group labelled by "event-log-time-zone"
    And the stored event setting "presentation.timezones.logs" should be "${value}"

The administrator picks a lifecycle policy in the form
    [Documentation]    The event update keeps the saved policies and the save_lifecycle_policies action
    ...                writes the new ones after it (EditElectionEventDataForm.tsx:1358-1391, :1427-1450;
    ...                windmill services/scheduled_outcome.rs:3195-3234).
    [Arguments]    ${group}    ${policy}    ${start}    ${value}
    Given the election event is imported with event setting "presentation.lifecycle_policies.${policy}" as "${start}"
    When the administrator opens the event data form
    And the administrator opens the "Voting lifecycle" section
    And the administrator picks "${value}" in the group labelled by "${group}"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    And the administrator opens the "Voting lifecycle" section
    Then the form should have "${value}" picked in the group labelled by "${group}"
    And the stored event setting "presentation.lifecycle_policies.${policy}" should be "${value}"

*** Test Cases ***
The administrator sets random election order in the event form
    [Tags]    pr
    [Template]    The administrator chooses an event policy in the form
    elections_order    alphabetical    random

The administrator sets the custom election order in the event form
    [Tags]    nightly
    [Template]    The administrator chooses an event policy in the form
    elections_order    random    custom

The administrator sets alphabetical election order in the event form
    [Tags]    nightly
    [Template]    The administrator chooses an event policy in the form
    elections_order    random    alphabetical

The administrator shows the cast vote log tab in the event form
    [Tags]    nightly
    [Template]    The administrator chooses an event policy in the form
    show_cast_vote_logs    hide-logs-tab    show-logs-tab

The administrator hides the cast vote log tab in the event form
    [Tags]    nightly
    [Template]    The administrator chooses an event policy in the form
    show_cast_vote_logs    show-logs-tab    hide-logs-tab

The administrator turns on skipping the election list in the event form
    [Tags]    nightly
    [Template]    The administrator switches an event setting in the form
    skip_election_list    false    on    true

The administrator turns off skipping the election list in the event form
    [Tags]    nightly
    [Template]    The administrator switches an event setting in the form
    skip_election_list    true    off    false

The administrator sets the logo address in the event form
    [Tags]    pr
    Given the election event is imported with event setting "presentation.logo_url" as "https://example.invalid/robot/old-logo.png"
    When the administrator opens the event data form
    And the administrator writes "https://example.invalid/robot/admin-logo.png" in "presentation.logo_url"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show "https://example.invalid/robot/admin-logo.png" for "presentation.logo_url"
    And the stored event setting "presentation.logo_url" should be "https://example.invalid/robot/admin-logo.png"
    And a screenshot of the edited field named event-logo-saved is saved
    When the administrator publishes the ballot
    Then the published ballot style setting "election_event_presentation.logo_url" should be "https://example.invalid/robot/admin-logo.png"

The administrator sets the event's external id in the general section of the event form
    [Documentation]    OVCS binds the event's external id in the event form's General section
    ...                (EditElectionEventDataForm.tsx:1530-1535), editable while the event has none.
    [Tags]    pr    scope:event    product:ovcs
    Given a synthetic election event with 1 eligible voters
    And the fixture leaves out the event setting "external_id"
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the event data form
    And the administrator writes "robot-admin-event-2026" in "external_id"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show "robot-admin-event-2026" for "external_id"
    And the stored event setting "external_id" should be "robot-admin-event-2026"

The administrator turns on the voter accessibility settings in the event form
    [Tags]    nightly    product:ovcs
    [Template]    The administrator chooses an event policy in the form
    voter_accessibility_settings_policy    disabled    enabled

The administrator turns off the voter accessibility settings in the event form
    [Tags]    nightly    product:ovcs
    [Template]    The administrator chooses an event policy in the form
    voter_accessibility_settings_policy    enabled    disabled

The administrator offers recorded audio instructions in the event form
    [Tags]    pr    product:ovcs
    [Template]    The administrator chooses an event policy in the form
    audio_instructions_policy    disabled    recorded

The administrator offers recorded or synthesized audio instructions in the event form
    [Tags]    nightly    product:ovcs
    [Template]    The administrator chooses an event policy in the form
    audio_instructions_policy    disabled    recorded-or-synthesized

The administrator turns off audio instructions in the event form
    [Tags]    nightly    product:ovcs
    [Template]    The administrator chooses an event policy in the form
    audio_instructions_policy    recorded    disabled

The administrator sets a screen capture warning in the event form
    [Tags]    nightly    product:ovcs
    [Template]    The administrator chooses an event policy in the form
    screen_capture_policy    disabled    warn

The administrator sets a screen capture warning with masking in the event form
    [Tags]    nightly    product:ovcs
    [Template]    The administrator chooses an event policy in the form
    screen_capture_policy    disabled    warn-and-mask

The administrator turns off the screen capture warning in the event form
    [Tags]    nightly    product:ovcs
    [Template]    The administrator chooses an event policy in the form
    screen_capture_policy    warn    disabled

The administrator requires SHA-256 file integrity in the event form
    [Tags]    nightly    product:ovcs
    [Template]    The administrator chooses an event policy in the form
    file_integrity_policy    OPTIONAL    REQUIRED_SHA256

The administrator makes file integrity optional in the event form
    [Documentation]    The initial event requires a SHA-256, so the fixture supplies the digest
    ...                of the synthetic voter file before the administrator changes the policy.
    [Tags]    nightly    product:ovcs
    [Template]    The administrator chooses an event policy in the form
    file_integrity_policy    REQUIRED_SHA256    OPTIONAL

The administrator turns off the ballot box seal in the event form
    [Tags]    nightly    product:ovcs
    [Template]    The administrator chooses an event policy in the form
    ballot_box_seal_policy    seal-at-close    do-not-seal

The administrator seals the ballot box at close in the event form
    [Tags]    pr    product:ovcs
    [Template]    The administrator chooses an event policy in the form
    ballot_box_seal_policy    do-not-seal    seal-at-close

The administrator makes the seal records public in the event form
    [Tags]    nightly    product:ovcs
    [Template]    The administrator chooses the seal record policy in the form
    restricted    public

The administrator restricts the seal records in the event form
    [Tags]    nightly    product:ovcs
    [Template]    The administrator chooses the seal record policy in the form
    public    restricted

The administrator refuses small anonymity batches in the event form
    [Tags]    nightly    product:ovcs
    [Template]    The administrator chooses an event policy in the form
    batch_anonymity_policy    warn    refuse

The administrator only warns about small anonymity batches in the event form
    [Tags]    nightly    product:ovcs
    [Template]    The administrator chooses an event policy in the form
    batch_anonymity_policy    refuse    warn

The administrator turns on ballot receipts signed by the ballot box in the event form
    [Tags]    nightly    scope:event.presentation.receipts    product:ovcs
    [Template]    The administrator chooses the receipts policy in the form
    disabled    signed-by-ballot-box

The administrator turns off ballot receipts in the event form
    [Tags]    nightly    scope:event.presentation.receipts    product:ovcs
    [Template]    The administrator chooses the receipts policy in the form
    signed-by-ballot-box    disabled

The administrator limits receipt checks until a date in the event form
    [Tags]    nightly    scope:event.presentation.receipts    product:ovcs
    [Template]    The administrator chooses the receipts check period in the form
    unlimited    until-date

The administrator allows receipt checks without a limit in the event form
    [Tags]    nightly    scope:event.presentation.receipts    product:ovcs
    [Template]    The administrator chooses the receipts check period in the form
    until-date    unlimited

The administrator keeps network data for forensic review in the privacy section
    [Tags]    nightly    product:ovcs
    [Template]    The administrator picks the network data policy in the privacy section
    do-not-store    forensic-store

The administrator stores no network data in the privacy section
    [Tags]    nightly    product:ovcs
    [Template]    The administrator picks the network data policy in the privacy section
    forensic-store    do-not-store

The administrator shows log times in the primary time zone
    [Tags]    nightly    scope:event.presentation.timezones    product:ovcs
    [Template]    The administrator picks the log times in the time zone settings
    election    primary

The administrator shows log times in each election's time zone
    [Tags]    nightly    scope:event.presentation.timezones    product:ovcs
    [Template]    The administrator picks the log times in the time zone settings
    primary    election

The administrator makes another configured time zone primary
    [Tags]    nightly    scope:event.presentation.timezones    product:ovcs
    Given the election event is imported with event setting "presentation.timezones" as {"configured": ["Europe/Madrid", "Asia/Tokyo"], "primary": "Europe/Madrid", "logs": "election"}
    When the administrator opens the event data form
    And the administrator opens the "Language, Date and Time" section
    And the administrator picks the time zone Asia/Tokyo in "Primary timezone"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    And the administrator opens the "Language, Date and Time" section
    Then the time zone field "Primary timezone" should show Asia/Tokyo
    And the stored event setting "presentation.timezones.primary" should be "Asia/Tokyo"

The administrator adds a configured time zone
    [Tags]    nightly    scope:event.presentation.timezones    product:ovcs
    Given the election event is imported with event setting "presentation.timezones" as {"configured": ["Europe/Madrid"], "primary": "Europe/Madrid", "logs": "election"}
    When the administrator opens the event data form
    And the administrator opens the "Language, Date and Time" section
    And the administrator picks the time zone Asia/Tokyo in "Configured timezones"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    And the administrator opens the "Language, Date and Time" section
    Then the time zone list "Configured timezones" should show Europe/Madrid, Asia/Tokyo
    And the stored event setting "presentation.timezones.configured" should be ["Europe/Madrid", "Asia/Tokyo"]

The administrator sets the initialization scope to the post
    [Tags]    nightly    scope:event.presentation.lifecycle_policies    product:ovcs
    [Template]    The administrator picks a lifecycle policy in the form
    lifecycle-initialization-scope    initialization_scope    event    post

The administrator sets the initialization scope to the event
    [Tags]    nightly    scope:event.presentation.lifecycle_policies    product:ovcs
    [Template]    The administrator picks a lifecycle policy in the form
    lifecycle-initialization-scope    initialization_scope    post    event

The administrator sets the initialization scope to the post and country
    [Tags]    nightly    scope:event.presentation.lifecycle_policies    product:ovcs
    [Template]    The administrator picks a lifecycle policy in the form
    lifecycle-initialization-scope    initialization_scope    post    post-and-country

The administrator refuses unsigned scheduled closes
    [Tags]    nightly    scope:event.presentation.lifecycle_policies    product:ovcs
    [Template]    The administrator picks a lifecycle policy in the form
    lifecycle-unsigned-close    unsigned_scheduled_close    run-as-system    refuse

The administrator runs unsigned scheduled closes as the system
    [Tags]    nightly    scope:event.presentation.lifecycle_policies    product:ovcs
    [Template]    The administrator picks a lifecycle policy in the form
    lifecycle-unsigned-close    unsigned_scheduled_close    refuse    run-as-system

The administrator turns on the event's optional voting features in one save
    [Documentation]    Each setting is changed with the control the event form binds to it
    ...                (EditElectionEventDataForm.tsx:1579-1596, :1709-1713, :1869-1880, :2084-2095,
    ...                :2234-2244, :2323-2362, :2392-2425, :2512-2524) and saved once.
    [Tags]    nightly
    Given a synthetic election event with 1 eligible voters
    And apply fixture settings    event.presentation.language_conf.language_detection_policy=browser-detect
    ...    event.presentation.voting_portal_datetime_format=locale-medium
    ...    event.presentation.show_user_profile=false
    ...    event.presentation.automatic_recount_policy=disabled
    ...    event.presentation.materials.policy=off
    ...    event.presentation.contest_encryption_policy=single-contest
    ...    event.presentation.decoded_ballot_inclusion_policy=not-included
    ...    event.presentation.ceremonies_policy=automated-ceremonies
    ...    event.presentation.weighted_voting_policy=disabled-weighted-voting
    ...    event.presentation.delegated_voting_policy=disabled
    ...    event.presentation.voting_portal_countdown_policy.policy=NO_COUNTDOWN
    ...    event.presentation.voter_signing_policy=with-signature
    ...    event.presentation.voter_certificate_policy=disabled
    ...    event.presentation.enrollment=disabled
    ...    event.presentation.otp=disabled
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the event data form
    And the administrator sets in the form    presentation.language_conf.language_detection_policy=force-default
    ...    presentation.voting_portal_datetime_format=iso-local
    ...    presentation.show_user_profile=true
    ...    presentation.automatic_recount_policy=enabled
    ...    presentation.materials.policy=optional
    ...    presentation.contest_encryption_policy=multiple-contests
    ...    presentation.decoded_ballot_inclusion_policy=included
    ...    presentation.ceremonies_policy=manual-ceremonies
    ...    presentation.weighted_voting_policy=areas-weighted-voting
    ...    presentation.delegated_voting_policy=enabled
    ...    presentation.voting_portal_countdown_policy.policy=COUNTDOWN
    ...    presentation.voter_signing_policy=no-signature
    ...    presentation.voter_certificate_policy=enabled
    ...    presentation.enrollment=enabled
    ...    presentation.otp=enabled
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show the settings    presentation.language_conf.language_detection_policy=force-default
    ...    presentation.voting_portal_datetime_format=iso-local
    ...    presentation.show_user_profile=true
    ...    presentation.automatic_recount_policy=enabled
    ...    presentation.materials.policy=optional
    ...    presentation.contest_encryption_policy=multiple-contests
    ...    presentation.decoded_ballot_inclusion_policy=included
    ...    presentation.ceremonies_policy=manual-ceremonies
    ...    presentation.weighted_voting_policy=areas-weighted-voting
    ...    presentation.delegated_voting_policy=enabled
    ...    presentation.voting_portal_countdown_policy.policy=COUNTDOWN
    ...    presentation.voter_signing_policy=no-signature
    ...    presentation.voter_certificate_policy=enabled
    ...    presentation.enrollment=enabled
    ...    presentation.otp=enabled
    And the stored event settings should be    presentation.language_conf.language_detection_policy="force-default"
    ...    presentation.voting_portal_datetime_format="iso-local"
    ...    presentation.show_user_profile=true
    ...    presentation.automatic_recount_policy="enabled"
    ...    presentation.materials.policy="optional"
    ...    presentation.contest_encryption_policy="multiple-contests"
    ...    presentation.decoded_ballot_inclusion_policy="included"
    ...    presentation.ceremonies_policy="manual-ceremonies"
    ...    presentation.weighted_voting_policy="areas-weighted-voting"
    ...    presentation.delegated_voting_policy="enabled"
    ...    presentation.voting_portal_countdown_policy.policy="COUNTDOWN"
    ...    presentation.voter_signing_policy="no-signature"
    ...    presentation.voter_certificate_policy="enabled"
    ...    presentation.enrollment="enabled"
    ...    presentation.otp="enabled"

The administrator turns off the event's optional voting features in one save
    [Documentation]    The opposite values of the previous case, from those values. Voter weights
    ...                need delegation off and decoded ballots left out (the form's validator,
    ...                EditElectionEventDataForm.tsx:700-735).
    [Tags]    nightly    product:ovcs
    Given a synthetic election event with 1 eligible voters
    And apply fixture settings    event.presentation.language_conf.language_detection_policy=force-default
    ...    event.presentation.voting_portal_datetime_format=iso-local
    ...    event.presentation.show_user_profile=true
    ...    event.presentation.automatic_recount_policy=enabled
    ...    event.presentation.materials.policy=optional
    ...    event.presentation.contest_encryption_policy=multiple-contests
    ...    event.presentation.decoded_ballot_inclusion_policy=included
    ...    event.presentation.ceremonies_policy=manual-ceremonies
    ...    event.presentation.weighted_voting_policy=areas-weighted-voting
    ...    event.presentation.delegated_voting_policy=enabled
    ...    event.presentation.voting_portal_countdown_policy.policy=COUNTDOWN
    ...    event.presentation.voter_signing_policy=no-signature
    ...    event.presentation.voter_certificate_policy=enabled
    ...    event.presentation.enrollment=enabled
    ...    event.presentation.otp=enabled
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the event data form
    And the administrator sets in the form    presentation.language_conf.language_detection_policy=browser-detect
    ...    presentation.voting_portal_datetime_format=us-12h
    ...    presentation.show_user_profile=false
    ...    presentation.automatic_recount_policy=disabled
    ...    presentation.materials.policy=mandatory_for_voting
    ...    presentation.contest_encryption_policy=single-contest
    ...    presentation.decoded_ballot_inclusion_policy=not-included
    ...    presentation.ceremonies_policy=automated-ceremonies
    ...    presentation.delegated_voting_policy=disabled
    ...    presentation.weighted_voting_policy=voters-weighted-voting
    ...    presentation.voting_portal_countdown_policy.policy=COUNTDOWN_WITH_ALERT
    ...    presentation.voter_signing_policy=with-credential
    ...    presentation.voter_certificate_policy=disabled
    ...    presentation.enrollment=disabled
    ...    presentation.otp=disabled
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show the settings    presentation.language_conf.language_detection_policy=browser-detect
    ...    presentation.voting_portal_datetime_format=us-12h
    ...    presentation.show_user_profile=false
    ...    presentation.automatic_recount_policy=disabled
    ...    presentation.materials.policy=mandatory_for_voting
    ...    presentation.contest_encryption_policy=single-contest
    ...    presentation.decoded_ballot_inclusion_policy=not-included
    ...    presentation.ceremonies_policy=automated-ceremonies
    ...    presentation.delegated_voting_policy=disabled
    ...    presentation.weighted_voting_policy=voters-weighted-voting
    ...    presentation.voting_portal_countdown_policy.policy=COUNTDOWN_WITH_ALERT
    ...    presentation.voter_signing_policy=with-credential
    ...    presentation.voter_certificate_policy=disabled
    ...    presentation.enrollment=disabled
    ...    presentation.otp=disabled
    And the stored event settings should be    presentation.language_conf.language_detection_policy="browser-detect"
    ...    presentation.voting_portal_datetime_format="us-12h"
    ...    presentation.show_user_profile=false
    ...    presentation.automatic_recount_policy="disabled"
    ...    presentation.materials.policy="mandatory_for_voting"
    ...    presentation.contest_encryption_policy="single-contest"
    ...    presentation.decoded_ballot_inclusion_policy="not-included"
    ...    presentation.ceremonies_policy="automated-ceremonies"
    ...    presentation.delegated_voting_policy="disabled"
    ...    presentation.weighted_voting_policy="voters-weighted-voting"
    ...    presentation.voting_portal_countdown_policy.policy="COUNTDOWN_WITH_ALERT"
    ...    presentation.voter_signing_policy="with-credential"
    ...    presentation.voter_certificate_policy="disabled"
    ...    presentation.enrollment="disabled"
    ...    presentation.otp="disabled"

The administrator turns off the release 10.1 event's optional voting features in one save
    [Documentation]    Release 10.1's half of the case above. Release 10.1 has no credential
    ...                signing (ui-core ElectionEventPresentation.ts:31-34), so the voter signing
    ...                policy goes from browser signatures back to none. Voter weights need delegation
    ...                off and decoded ballots left out (EditElectionEventDataForm.tsx:548-579).
    [Tags]    nightly    product:release-10.1
    Given a synthetic election event with 1 eligible voters
    And apply fixture settings    event.presentation.language_conf.language_detection_policy=force-default
    ...    event.presentation.voting_portal_datetime_format=iso-local
    ...    event.presentation.show_user_profile=true
    ...    event.presentation.automatic_recount_policy=enabled
    ...    event.presentation.materials.policy=optional
    ...    event.presentation.contest_encryption_policy=multiple-contests
    ...    event.presentation.decoded_ballot_inclusion_policy=included
    ...    event.presentation.ceremonies_policy=manual-ceremonies
    ...    event.presentation.weighted_voting_policy=areas-weighted-voting
    ...    event.presentation.delegated_voting_policy=enabled
    ...    event.presentation.voting_portal_countdown_policy.policy=COUNTDOWN
    ...    event.presentation.voter_signing_policy=with-signature
    ...    event.presentation.voter_certificate_policy=enabled
    ...    event.presentation.enrollment=enabled
    ...    event.presentation.otp=enabled
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the event data form
    And the administrator sets in the form    presentation.language_conf.language_detection_policy=browser-detect
    ...    presentation.voting_portal_datetime_format=us-12h
    ...    presentation.show_user_profile=false
    ...    presentation.automatic_recount_policy=disabled
    ...    presentation.materials.policy=mandatory_for_voting
    ...    presentation.contest_encryption_policy=single-contest
    ...    presentation.decoded_ballot_inclusion_policy=not-included
    ...    presentation.ceremonies_policy=automated-ceremonies
    ...    presentation.delegated_voting_policy=disabled
    ...    presentation.weighted_voting_policy=voters-weighted-voting
    ...    presentation.voting_portal_countdown_policy.policy=COUNTDOWN_WITH_ALERT
    ...    presentation.voter_signing_policy=no-signature
    ...    presentation.voter_certificate_policy=disabled
    ...    presentation.enrollment=disabled
    ...    presentation.otp=disabled
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show the settings    presentation.language_conf.language_detection_policy=browser-detect
    ...    presentation.voting_portal_datetime_format=us-12h
    ...    presentation.show_user_profile=false
    ...    presentation.automatic_recount_policy=disabled
    ...    presentation.materials.policy=mandatory_for_voting
    ...    presentation.contest_encryption_policy=single-contest
    ...    presentation.decoded_ballot_inclusion_policy=not-included
    ...    presentation.ceremonies_policy=automated-ceremonies
    ...    presentation.delegated_voting_policy=disabled
    ...    presentation.weighted_voting_policy=voters-weighted-voting
    ...    presentation.voting_portal_countdown_policy.policy=COUNTDOWN_WITH_ALERT
    ...    presentation.voter_signing_policy=no-signature
    ...    presentation.voter_certificate_policy=disabled
    ...    presentation.enrollment=disabled
    ...    presentation.otp=disabled
    And the stored event settings should be    presentation.language_conf.language_detection_policy="browser-detect"
    ...    presentation.voting_portal_datetime_format="us-12h"
    ...    presentation.show_user_profile=false
    ...    presentation.automatic_recount_policy="disabled"
    ...    presentation.materials.policy="mandatory_for_voting"
    ...    presentation.contest_encryption_policy="single-contest"
    ...    presentation.decoded_ballot_inclusion_policy="not-included"
    ...    presentation.ceremonies_policy="automated-ceremonies"
    ...    presentation.delegated_voting_policy="disabled"
    ...    presentation.weighted_voting_policy="voters-weighted-voting"
    ...    presentation.voting_portal_countdown_policy.policy="COUNTDOWN_WITH_ALERT"
    ...    presentation.voter_signing_policy="no-signature"
    ...    presentation.voter_certificate_policy="disabled"
    ...    presentation.enrollment="disabled"
    ...    presentation.otp="disabled"

The administrator sets the remaining offered values of the event's lists in one save
    [Tags]    nightly
    Given a synthetic election event with 1 eligible voters
    And apply fixture settings    event.presentation.voting_portal_datetime_format=iso-local
    ...    event.presentation.materials.policy=optional
    ...    event.presentation.weighted_voting_policy=areas-weighted-voting
    ...    event.presentation.voting_portal_countdown_policy.policy=COUNTDOWN
    ...    event.presentation.voter_signing_policy=no-signature
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the event data form
    And the administrator sets in the form    presentation.voting_portal_datetime_format=date-only
    ...    presentation.materials.policy=off
    ...    presentation.weighted_voting_policy=disabled-weighted-voting
    ...    presentation.voting_portal_countdown_policy.policy=NO_COUNTDOWN
    ...    presentation.voter_signing_policy=with-signature
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show the settings    presentation.voting_portal_datetime_format=date-only
    ...    presentation.materials.policy=off
    ...    presentation.weighted_voting_policy=disabled-weighted-voting
    ...    presentation.voting_portal_countdown_policy.policy=NO_COUNTDOWN
    ...    presentation.voter_signing_policy=with-signature
    And the stored event settings should be    presentation.voting_portal_datetime_format="date-only"
    ...    presentation.materials.policy="off"
    ...    presentation.weighted_voting_policy="disabled-weighted-voting"
    ...    presentation.voting_portal_countdown_policy.policy="NO_COUNTDOWN"
    ...    presentation.voter_signing_policy="with-signature"

The administrator sets the legacy 24-hour date format in the event form
    [Tags]    nightly
    [Template]    The administrator chooses an event policy in the form
    voting_portal_datetime_format    iso-local    legacy-gb-24h

The administrator sets the locale date format in the event form
    [Tags]    nightly
    [Template]    The administrator chooses an event policy in the form
    voting_portal_datetime_format    iso-local    locale-medium

The administrator sets the comma-period number format in the event form
    [Tags]    nightly    product:release-10.1
    [Template]    The administrator chooses an event policy in the form
    number_format_policy    period-comma    comma-period

The administrator sets the period-comma number format in the event form
    [Tags]    nightly    product:release-10.1
    [Template]    The administrator chooses an event policy in the form
    number_format_policy    comma-period    period-comma

The administrator sets the space-comma number format in the event form
    [Tags]    nightly    product:release-10.1
    [Template]    The administrator chooses an event policy in the form
    number_format_policy    comma-period    space-comma

The administrator sets the space-period number format in the event form
    [Tags]    nightly    product:release-10.1
    [Template]    The administrator chooses an event policy in the form
    number_format_policy    comma-period    space-period

The administrator sets the apostrophe-period number format in the event form
    [Tags]    nightly    product:release-10.1
    [Template]    The administrator chooses an event policy in the form
    number_format_policy    comma-period    apostrophe-period

The administrator sets a custom date format in the event form
    [Documentation]    "custom" stores the pattern written in the field it opens
    ...                (EditElectionEventDataForm.tsx:1027-1036, :1619-1643).
    [Tags]    nightly
    Given the election event is imported with event setting "presentation.voting_portal_datetime_format" as "iso-local"
    When the administrator opens the event data form
    And the administrator chooses "custom" for "presentation.voting_portal_datetime_format"
    And the administrator writes "dd/MM/yyyy HH:mm" in "presentation.voting_portal_datetime_format.custom"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show "custom" for "presentation.voting_portal_datetime_format"
    And the form should show "dd/MM/yyyy HH:mm" for "presentation.voting_portal_datetime_format.custom"
    And the stored event setting "presentation.voting_portal_datetime_format" should be {"custom": "dd/MM/yyyy HH:mm"}

The administrator offers every voting channel in the event form
    [Documentation]    OVCS offers four event channels. The election form separately tests
    ...                paper voting under an event that lists paper in its channel settings.
    [Tags]    nightly    scope:voting_channels
    Given a synthetic election event with 1 eligible voters
    And apply fixture settings    event.voting_channels={"online": true, "kiosk": false, "telephone": false, "paper": false, "early_voting": false}
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the event data form
    Then the event form should omit the paper voting switch
    When the administrator sets in the form    voting_channels[kiosk]=true
    ...    voting_channels[telephone]=true
    ...    voting_channels[early_voting]=true
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show the settings    voting_channels[online]=true
    ...    voting_channels[kiosk]=true
    ...    voting_channels[telephone]=true
    ...    voting_channels[early_voting]=true
    And the stored event settings should be    voting_channels.online=true
    ...    voting_channels.kiosk=true
    ...    voting_channels.telephone=true
    ...    voting_channels.early_voting=true

The administrator withdraws every voting channel in the event form
    [Documentation]    OVCS offers four event channels. The election form separately tests
    ...                paper voting under an event that lists paper in its channel settings.
    [Tags]    nightly    scope:voting_channels
    Given a synthetic election event with 1 eligible voters
    And apply fixture settings    event.voting_channels={"online": true, "kiosk": true, "telephone": true, "paper": true, "early_voting": true}
    ...    area.presentation.allow_early_voting=allow_early_voting
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the event data form
    Then the event form should omit the paper voting switch
    When the administrator sets in the form    voting_channels[online]=false
    ...    voting_channels[kiosk]=false
    ...    voting_channels[telephone]=false
    ...    voting_channels[early_voting]=false
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show the settings    voting_channels[online]=false
    ...    voting_channels[kiosk]=false
    ...    voting_channels[telephone]=false
    ...    voting_channels[early_voting]=false
    And the stored event settings should be    voting_channels.online=false
    ...    voting_channels.kiosk=false
    ...    voting_channels.telephone=false
    ...    voting_channels.early_voting=false

The administrator writes the event's addresses, style sheet and countdown times in the event form
    [Documentation]    Text and number fields of the event form (EditElectionEventDataForm.tsx:1801-1816, :2445-2475),
    ...                saved once. The countdown times are editable while a countdown is chosen.
    [Tags]    nightly
    Given a synthetic election event with 1 eligible voters
    And apply fixture settings    event.presentation.voting_portal_countdown_policy={"policy": "COUNTDOWN_WITH_ALERT", "countdown_anticipation_secs": 60, "countdown_alert_anticipation_secs": 180}
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the event data form
    And the administrator writes "https://robot.example/finished" in "presentation.redirect_finish_url"
    And the administrator writes "https://robot.example/kiosk" in "presentation.kiosk_redirect_finish_url"
    And the administrator writes ".robot-admin { color: #123456; }" in "presentation.css"
    And the administrator writes "90" in "presentation.voting_portal_countdown_policy.countdown_anticipation_secs"
    And the administrator writes "240" in "presentation.voting_portal_countdown_policy.countdown_alert_anticipation_secs"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show "https://robot.example/finished" for "presentation.redirect_finish_url"
    And the form should show "https://robot.example/kiosk" for "presentation.kiosk_redirect_finish_url"
    And the form should show ".robot-admin { color: #123456; }" for "presentation.css"
    And the form should show "90" for "presentation.voting_portal_countdown_policy.countdown_anticipation_secs"
    And the form should show "240" for "presentation.voting_portal_countdown_policy.countdown_alert_anticipation_secs"
    And the stored event setting "presentation.redirect_finish_url" should be "https://robot.example/finished"
    And the stored event setting "presentation.kiosk_redirect_finish_url" should be "https://robot.example/kiosk"
    And the stored event setting "presentation.css" should be ".robot-admin { color: #123456; }"
    And the stored event setting "presentation.voting_portal_countdown_policy.countdown_anticipation_secs" should be 90
    And the stored event setting "presentation.voting_portal_countdown_policy.countdown_alert_anticipation_secs" should be 240

The administrator sets the receipt check deadline in the event form
    [Documentation]    The deadline is a datetime-local field shown with "until-date"
    ...                (EditElectionEventDataForm.tsx:2150-2172). It shows the stored instant in the
    ...                browser's time zone and stores `new Date(local).toISOString()`
    ...                (services/BallotReceipts.ts:37-38), so the browser keeps time in a pinned zone
    ...                and both the shown and the stored values are computed for that zone.
    [Tags]    nightly    product:ovcs
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.receipts" is {"policy": "disabled", "checks_period_policy": "until-date", "checks_available_until": "2026-12-31T10:00:00.000Z"}
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the admin browser keeps time in Europe/Madrid
    And the administrator opens the event data form
    And the form should show the local time of 2026-12-31T10:00:00.000Z for "presentation.receipts.checks_available_until"
    And the administrator writes "2027-01-15T10:30" in "presentation.receipts.checks_available_until"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show "2027-01-15T10:30" for "presentation.receipts.checks_available_until"
    And the stored event setting "presentation.receipts.checks_available_until" should be the instant of 2027-01-15T10:30 in the pinned zone

The administrator sets the custom address prefixes in the event form
    [Documentation]    Login, enrollment and SAML prefixes (EditElectionEventDataForm.tsx:1907-1995).
    ...                The record update stores them (:1444-1456). Saving also asks the
    ...                set_custom_urls action for each prefix (:1214-1290, :1409), which writes Cloudflare
    ...                page rules and DNS records (packages/windmill/src/services/custom_url.rs:317-364,
    ...                :549-609), not Keycloak; that effect is outside the stack and not asserted here.
    [Tags]    nightly
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.custom_urls" is {"login": "", "enrollment": "", "saml": ""}
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the event data form
    And the administrator writes "robot-login" in "presentation.custom_urls.login"
    And the administrator writes "robot-enroll" in "presentation.custom_urls.enrollment"
    And the administrator writes "robot-saml" in "presentation.custom_urls.saml"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show "robot-login" for "presentation.custom_urls.login"
    And the form should show "robot-enroll" for "presentation.custom_urls.enrollment"
    And the form should show "robot-saml" for "presentation.custom_urls.saml"
    And the stored event setting "presentation.custom_urls.login" should be "robot-login"
    And the stored event setting "presentation.custom_urls.enrollment" should be "robot-enroll"
    And the stored event setting "presentation.custom_urls.saml" should be "robot-saml"

The administrator finds the event by its English name and sees its English description
    [Tags]    nightly
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.i18n.en.name" is "Harbour council ballot"
    And the event setting "presentation.i18n.en.description" is "Choose a harbour representative"
    And the event setting "description" is "Internal event description"
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the event data form
    Then the form should show the settings    presentation.i18n[en].name=Harbour council ballot
    ...    presentation.i18n[en].description=Choose a harbour representative
    When the administrator writes "Choose a council representative" in "presentation.i18n[en].description"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show "Choose a council representative" for "presentation.i18n[en].description"
    And the stored event setting "description" should be "Choose a council representative"

The Keys tab lists the named ceremony for an election without permission labels
    [Tags]    nightly    scope:keys_ceremony
    Given a synthetic election event with 1 eligible voters
    When the administrator imports the election event
    And the administrator starts an automatic key ceremony named "Harbour keys"
    Then the ceremony should be available without a permission label
    When the administrator signs in to the admin portal
    Then the Keys tab should list the ceremony named "Harbour keys"
