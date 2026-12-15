# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Election event policies an administrator chooses, from import to the published ballot.
...              Release 10.1-only policies (platform branding, number format) follow the weighted
...              voting cases and are tagged product:release-10.1. OVCS-only policies are at the end,
...              tagged product:ovcs; what the services do with them is in
...              ballot-box-and-privacy-policies.robot and settings-refused-at-import.robot.
...              Each configured event in configured-events.json is imported once through step-cli
...              and published; every case only reads it back. These are import, storage and
...              publication contracts: they show the product keeps each value in the stored event
...              and in the ballot style the voting portal downloads, not what a voter sees.
Library          ../common/BatteryElection.py
Library          EventContracts.py
Test Template    The event policy is stored and published
Test Timeout     10 minutes
Test Tags        lane-stack    scope:event.presentation    contract    layer:import-persistence-publication-contract

*** Keywords ***
The event policy is stored and published
    [Arguments]    ${event}    ${setting}    ${value}
    Then in event ${event} the stored event setting "presentation.${setting}" should be ${value}
    And in event ${event} the published ballot style setting "election_event_presentation.${setting}" should be ${value}

*** Test Cases ***                                                       EVENT    SETTING                             VALUE
The published ballot requests random election order                                     A        elections_order                     "random"
The published ballot requests the custom election order                                 B        elections_order                     "custom"
The published ballot requests alphabetical election order                                      C        elections_order                     "alphabetical"
The published ballot keeps the manual ceremonies policy                                A        ceremonies_policy                   "manual-ceremonies"
The published ballot keeps the automated ceremonies policy                                   B        ceremonies_policy                   "automated-ceremonies"
The published ballot keeps multiple-contest encryption                                      A        contest_encryption_policy           "multiple-contests"
The published ballot keeps single-contest encryption                                     B        contest_encryption_policy           "single-contest"
The published ballot keeps decoded ballots included                              A        decoded_ballot_inclusion_policy     "included"
The published ballot keeps decoded ballots not included                          B        decoded_ballot_inclusion_policy     "not-included"
The published ballot keeps delegated voting enabled                                              A        delegated_voting_policy             "enabled"
The published ballot keeps delegated voting disabled                                             B        delegated_voting_policy             "disabled"
The published ballot keeps enrollment enabled                                              A        enrollment                          "enabled"
The published ballot keeps enrollment disabled                                             B        enrollment                          "disabled"
The published ballot keeps one key ceremony for the event                                   A        keys_ceremony_policy                "ELECTION_EVENT"
The published ballot keeps one key ceremony per election                                   B        keys_ceremony_policy                "ELECTION"
The published ballot keeps the event not locked down                                             A        locked_down                         "not-locked-down"
The published ballot keeps one-time passwords enabled                                           A        otp                                 "enabled"
The published ballot keeps one-time passwords disabled                                          B        otp                                 "disabled"
The published ballot keeps the always-publish policy                                             A        publish_policy                      "always"
The published ballot keeps the publish-after-lockdown policy                                B        publish_policy                      "after-lockdown"
The published ballot requests the cast vote log tab                                         A        show_cast_vote_logs                 "show-logs-tab"
The published ballot requests no cast vote log tab                                  B        show_cast_vote_logs                 "hide-logs-tab"
The published ballot requests the voter profile                                                 A        show_user_profile                   true
The published ballot requests no voter profile                                          B        show_user_profile                   false
The published ballot requests skipping the election list                                            A        skip_election_list                  true
The published ballot requests the election list                                             B        skip_election_list                  false
The published ballot keeps voter certificates enabled                                           A        voter_certificate_policy            "enabled"
The published ballot keeps voter certificates disabled                                          B        voter_certificate_policy            "disabled"
The published ballot requests signed ballots                                                A        voter_signing_policy                "with-signature"
The published ballot requests unsigned ballots                                         B        voter_signing_policy                "no-signature"
The published ballot keeps area-weighted voting                                               A        weighted_voting_policy              "areas-weighted-voting"
The published ballot keeps voter-weighted voting                                              B        weighted_voting_policy              "voters-weighted-voting"
The published ballot keeps weighted voting disabled                                                   C        weighted_voting_policy              "disabled-weighted-voting"
The published ballot requests the platform branding
    [Tags]    product:release-10.1
    A    platform_branding_policy    "show"
The published ballot requests no platform branding
    [Tags]    product:release-10.1
    B    platform_branding_policy    "hide"
The published ballot requests the comma-period number format
    [Tags]    product:release-10.1
    A    number_format_policy    "comma-period"
The published ballot requests the period-comma number format
    [Tags]    product:release-10.1
    B    number_format_policy    "period-comma"
The published ballot requests the space-comma number format
    [Tags]    product:release-10.1
    C    number_format_policy    "space-comma"
The published ballot requests the space-period number format
    [Tags]    product:release-10.1
    D    number_format_policy    "space-period"
The published ballot requests the apostrophe-period number format
    [Tags]    product:release-10.1
    E    number_format_policy    "apostrophe-period"
Without a number format the published ballot requests none
    [Tags]    product:release-10.1
    [Template]    NONE
    Then in event F the stored event has no "presentation.number_format_policy" setting
    And in event F the published ballot style setting "election_event_presentation.number_format_policy" should be null
The published ballot requests the legacy British 24-hour date format                              A        voting_portal_datetime_format       "legacy-gb-24h"
The published ballot requests the ISO local date format                                           B        voting_portal_datetime_format       "iso-local"
The published ballot requests the US 12-hour date format                                          C        voting_portal_datetime_format       "us-12h"
The published ballot requests the medium locale date format                             D        voting_portal_datetime_format       "locale-medium"
The published ballot requests the date-only format                                           E        voting_portal_datetime_format       "date-only"
The published ballot requests a custom date pattern                                               F        voting_portal_datetime_format       {"custom": "yyyy-MM-dd HH:mm"}
The published ballot keeps the voter-id ballot identity
    [Tags]    product:ovcs
    A    ballot_identity    "voter-id"
The published ballot keeps network data out of storage
    [Tags]    product:ovcs
    A    network_data_policy    "do-not-store"
The published ballot keeps network data for forensics
    [Tags]    product:ovcs
    P    network_data_policy    "forensic-store"
The published ballot offers voter accessibility settings
    [Tags]    product:ovcs
    A    voter_accessibility_settings_policy    "enabled"
The published ballot offers no voter accessibility settings
    [Tags]    product:ovcs
    B    voter_accessibility_settings_policy    "disabled"
The published ballot requests recorded audio instructions
    [Tags]    product:ovcs
    A    audio_instructions_policy    "recorded"
The published ballot requests no audio instructions
    [Tags]    product:ovcs
    B    audio_instructions_policy    "disabled"
The published ballot requests recorded or synthesized audio instructions
    [Tags]    product:ovcs
    C    audio_instructions_policy    "recorded-or-synthesized"
The published ballot requests screen capture warnings
    [Tags]    product:ovcs
    A    screen_capture_policy    "warn"
The published ballot requests no screen capture deterrents
    [Tags]    product:ovcs
    B    screen_capture_policy    "disabled"
The published ballot requests screen capture warnings and masking
    [Tags]    product:ovcs
    C    screen_capture_policy    "warn-and-mask"
The published ballot keeps ballot trackers bound to the ballot style
    [Tags]    product:ovcs
    A    ballot_tracker_policy    "style-bound"
The published ballot allows legacy ballot trackers
    [Tags]    product:ovcs
    B    ballot_tracker_policy    "allow-legacy"
The published ballot keeps the software electoral log signer
    [Tags]    product:ovcs
    A    electoral_log_signer_policy    "software"
The published ballot warns about small ballot batches
    [Tags]    product:ovcs
    A    batch_anonymity_policy    "warn"
The published ballot refuses small ballot batches
    [Tags]    product:ovcs
    B    batch_anonymity_policy    "refuse"
The published ballot keeps voter file digests optional
    [Tags]    product:ovcs
    A    file_integrity_policy    "OPTIONAL"
