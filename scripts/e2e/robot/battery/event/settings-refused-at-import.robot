# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    An administrator who imports an event file with a value the product does not accept
...              gets the import refused, and no event is created. Each case changes one setting of the
...              exported fixture (or one combination, where the rule is about the combination) and
...              imports it through step-cli.
...
...              OVCS refuses in two places. Harvest first checks the file with sequent-core
...              election_config::validate (windmill services/import/import_election_event.rs
...              check_bundle, called from harvest src/routes/insert_election_event.rs), and step-cli
...              prints its answer ("Error checking import: ..."). A value that passes that check is
...              refused by the import task when windmill writes the event and its candidates through
...              the typed structs (sequent-core types/hasura/extra.rs:34-110). The transaction returns
...              the original cause after rollback. The import adds context
...              (services/import/import_election_event.rs:2994) and the task logs the chain with {:#}
...              (windmill tasks/import_election_event.rs:253). So the task log names the step that
...              failed, "Error inserting election event" (:1983-1985) or "Error inserting candidates"
...              (:2071-2078), and serde's own reason, and these cases check both. The control case
...              imports the unchanged file and finds it by the case file's external id.
...
...              Release 10.1 has no such file check (no sequent-core election_config): harvest checks
...              only the zip and the JSON shape (src/routes/insert_election_event.rs:278-308), so
...              presentation values fail in the import task. Its task log names only the failed step:
...              windmill wraps the error with Display (services/import/import_election_event.rs:2087),
...              which drops serde's reason, so on 10.1 the import task cases check the step and
...              settings-refused-by-ballot-builder.robot shows the reason. Values OVCS refuses when
...              the file is checked but 10.1 refuses in the import task have one tagged case per
...              product; refusals of OVCS-only settings are tagged product:ovcs.
Library          ../common/BatteryElection.py
Library          EventContracts.py
Test Teardown    Remove the local fixture and CLI session
Test Timeout     5 minutes
Test Tags        lane-stack    expected-refusal    layer:expected-refusal

*** Keywords ***
An event with this setting is refused by the import task
    [Arguments]    ${owner}    ${setting}    ${value}    ${step}    ${reason}
    Given a synthetic election event with 1 eligible voters
    And the ${owner} setting "${setting}" is ${value}
    When importing the election event should be refused
    Then the import task should have failed
    And the import refusal should report "Error processing election event file: ${step}"
    And the failed import task should give the cause "${reason}"
    And no election event from this case should be stored

An event with this setting is refused when the file is checked
    [Arguments]    ${owner}    ${setting}    ${value}    ${reason}
    Given a synthetic election event with 1 eligible voters
    And the ${owner} setting "${setting}" is ${value}
    When importing the election event should be refused
    Then the import refusal should report "${reason}"
    And no election event from this case should be stored

*** Test Cases ***
The unchanged event file imports and its election is found by the case's external id
    [Documentation]    The matched control: the same file, every setting valid.
    [Tags]    scope:event    -expected-refusal    -layer:expected-refusal    layer:import-persistence-publication-contract
    Given a synthetic election event with 1 eligible voters
    When the administrator imports the election event
    Then an election event from this case should be stored

The import refuses an unknown election order
    [Documentation]    Harvest's file check (sequent-core election_config/validate.rs check_event_presentation).
    [Tags]    scope:event.presentation    product:ovcs
    [Template]    An event with this setting is refused when the file is checked
    event    presentation.elections_order    "robot-shuffled"    'robot-shuffled' is not a valid elections_order; expected one of custom, alphabetical, random

The import task refuses an unknown election order
    [Documentation]    Release 10.1 has no file check for this value; the import task refuses it.
    [Tags]    scope:event.presentation    product:release-10.1
    [Template]    An event with this setting is refused by the import task
    event    presentation.elections_order    "robot-shuffled"    Error inserting election event    unknown variant `robot-shuffled`, expected one of `random`, `custom`, `alphabetical`

The import refuses an unknown ceremonies policy
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.ceremonies_policy    "robot-ceremonies"    Error inserting election event    unknown variant `robot-ceremonies`, expected `manual-ceremonies` or `automated-ceremonies`

The import refuses an unknown contest encryption policy
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.contest_encryption_policy    "robot-encryption"    Error inserting election event    unknown variant `robot-encryption`, expected `multiple-contests` or `single-contest`

The import refuses an unknown decoded ballot inclusion policy
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.decoded_ballot_inclusion_policy    "robot-inclusion"    Error inserting election event    unknown variant `robot-inclusion`, expected `included` or `not-included`

The import refuses an unknown delegated voting policy
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.delegated_voting_policy    "robot-delegation"    Error inserting election event    unknown variant `robot-delegation`, expected `disabled` or `enabled`

The import refuses an unknown enrollment policy
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.enrollment    "robot-enrollment"    Error inserting election event    unknown variant `robot-enrollment`, expected `enabled` or `disabled`

The import refuses an unknown one-time password policy
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.otp    "robot-otp"    Error inserting election event    unknown variant `robot-otp`, expected `enabled` or `disabled`

The import refuses an unknown key ceremony policy
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.keys_ceremony_policy    "robot-keys"    Error inserting election event    unknown variant `robot-keys`, expected `ELECTION_EVENT` or `ELECTION`

The import refuses a key ceremony policy written in lower case
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.keys_ceremony_policy    "election-event"    Error inserting election event    unknown variant `election-event`, expected `ELECTION_EVENT` or `ELECTION`

The import refuses an unknown lockdown state
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.locked_down    "robot-lock"    Error inserting election event    unknown variant `robot-lock`, expected `locked-down` or `not-locked-down`

The import refuses an unknown publish policy
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.publish_policy    "robot-publish"    Error inserting election event    unknown variant `robot-publish`, expected `always` or `after-lockdown`

The import refuses an unknown cast vote log policy
    [Tags]    scope:event.presentation    product:ovcs
    [Template]    An event with this setting is refused when the file is checked
    event    presentation.show_cast_vote_logs    "robot-logs"    'robot-logs' is not a valid show_cast_vote_logs; expected one of show-logs-tab, hide-logs-tab

The import task refuses an unknown cast vote log policy
    [Documentation]    Release 10.1 has no file check for this value; the import task refuses it.
    [Tags]    scope:event.presentation    product:release-10.1
    [Template]    An event with this setting is refused by the import task
    event    presentation.show_cast_vote_logs    "robot-logs"    Error inserting election event    unknown variant `robot-logs`, expected `show-logs-tab` or `hide-logs-tab`

The import refuses an unknown voter certificate policy
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.voter_certificate_policy    "robot-certificates"    Error inserting election event    unknown variant `robot-certificates`, expected `disabled` or `enabled`

The import refuses an unknown voter signing policy
    [Documentation]    Both products refuse it in the import task; release 10.1 offers no
    ...                `with-credential` variant, which only its unchecked reason would name.
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.voter_signing_policy    "robot-signing"    Error inserting election event    unknown variant `robot-signing`, expected one of `no-signature`, `with-signature`, `with-credential`

The import refuses the credential signing policy where the product does not offer it
    [Documentation]    Release 10.1 signs ballots with no credential (sequent-core ballot.rs
    ...                VoterSigningPolicy); OVCS accepts `with-credential`.
    [Tags]    scope:event.presentation    product:release-10.1
    [Template]    An event with this setting is refused by the import task
    event    presentation.voter_signing_policy    "with-credential"    Error inserting election event    unknown variant `with-credential`, expected `no-signature` or `with-signature`

The import refuses an unknown weighted voting policy
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.weighted_voting_policy    "robot-weights"    Error inserting election event    unknown variant `robot-weights`, expected one of `disabled-weighted-voting`, `areas-weighted-voting`, `voters-weighted-voting`

The import refuses an unknown date format
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.voting_portal_datetime_format    "robot-calendar"    Error inserting election event    unknown variant `robot-calendar`, expected one of `legacy-gb-24h`, `iso-local`, `us-12h`, `locale-medium`, `date-only`, `custom`

The import refuses a profile setting that is not yes or no
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.show_user_profile    "robot-yes-profile"    Error inserting election event    invalid type: string "robot-yes-profile", expected a boolean

The import refuses an election list setting that is not yes or no
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.skip_election_list    "robot-yes-skip"    Error inserting election event    invalid type: string "robot-yes-skip", expected a boolean

The import refuses event titles that are not translations
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.i18n    "robot-title"    Error inserting election event    invalid type: string "robot-title", expected a map

The import refuses a custom sign-in address that is not text
    [Tags]    scope:event.presentation.custom_urls
    [Template]    An event with this setting is refused by the import task
    event    presentation.custom_urls.login    4401    Error inserting election event    invalid type: integer `4401`, expected a string

The import refuses a custom enrollment address that is not text
    [Tags]    scope:event.presentation.custom_urls
    [Template]    An event with this setting is refused by the import task
    event    presentation.custom_urls.enrollment    4402    Error inserting election event    invalid type: integer `4402`, expected a string

The import refuses a custom SAML address that is not text
    [Tags]    scope:event.presentation.custom_urls
    [Template]    An event with this setting is refused by the import task
    event    presentation.custom_urls.saml    4403    Error inserting election event    invalid type: integer `4403`, expected a string

The import refuses an unknown support materials policy
    [Tags]    scope:event.presentation.materials
    [Template]    An event with this setting is refused by the import task
    event    presentation.materials.policy    "robot-materials"    Error inserting election event    unknown variant `robot-materials`, expected one of `off`, `optional`, `mandatory_for_voting`

The import refuses an unknown countdown policy
    [Tags]    scope:event.presentation.voting_portal_countdown_policy
    [Template]    An event with this setting is refused by the import task
    event    presentation.voting_portal_countdown_policy    {"policy": "robot-countdown"}    Error inserting election event    unknown variant `robot-countdown`, expected one of `NO_COUNTDOWN`, `COUNTDOWN`, `COUNTDOWN_WITH_ALERT`

The import refuses a negative countdown lead time
    [Tags]    scope:event.presentation.voting_portal_countdown_policy
    [Template]    An event with this setting is refused by the import task
    event    presentation.voting_portal_countdown_policy    {"policy": "COUNTDOWN", "countdown_anticipation_secs": -4404}    Error inserting election event    invalid value: integer `-4404`, expected u64

The import refuses a countdown alert time written as words
    [Tags]    scope:event.presentation.voting_portal_countdown_policy
    [Template]    An event with this setting is refused by the import task
    event    presentation.voting_portal_countdown_policy    {"policy": "COUNTDOWN_WITH_ALERT", "countdown_alert_anticipation_secs": "robot-a-minute"}    Error inserting election event    invalid type: string "robot-a-minute", expected u64

The import refuses an unknown language detection policy
    [Tags]    scope:presentation.language_conf
    [Template]    An event with this setting is refused by the import task
    event    presentation.language_conf    {"enabled_language_codes": ["en"], "default_language_code": "en", "language_detection_policy": "robot-detect"}    Error inserting election event    unknown variant `robot-detect`, expected `browser-detect` or `force-default`

The import refuses offered languages given as one text
    [Tags]    scope:presentation.language_conf
    [Template]    An event with this setting is refused by the import task
    event    presentation.language_conf    {"enabled_language_codes": "robot-en", "default_language_code": "en"}    Error inserting election event    invalid type: string "robot-en", expected a sequence

The import refuses a default language that is not text
    [Tags]    scope:presentation.language_conf
    [Template]    An event with this setting is refused by the import task
    event    presentation.language_conf    {"enabled_language_codes": ["en"], "default_language_code": 4405}    Error inserting election event    invalid type: integer `4405`, expected a string

The import refuses an online channel flag that is not yes or no, which leaves no way of voting open
    [Documentation]    The fixture opens only the online channel, so no other channel is on either:
    ...                harvest's file check refuses an event with no way of voting
    ...                (sequent-core election_config/validate.rs check_voting_channels).
    [Tags]    scope:voting_channels    product:ovcs
    [Template]    An event with this setting is refused when the file is checked
    event    voting_channels.online    "robot-yes-online"    no way of voting is open, so nobody can vote

The import refuses an online channel flag that is not yes or no
    [Documentation]    Release 10.1 has no file check; the import task refuses the flag itself.
    [Tags]    scope:voting_channels    product:release-10.1
    [Template]    An event with this setting is refused by the import task
    event    voting_channels.online    "robot-yes-online"    Error inserting election event    invalid type: string "robot-yes-online", expected a boolean

The import refuses a kiosk channel flag that is not yes or no
    [Tags]    scope:voting_channels
    [Template]    An event with this setting is refused by the import task
    event    voting_channels.kiosk    "robot-yes-kiosk"    Error inserting election event    invalid type: string "robot-yes-kiosk", expected a boolean

The import refuses a telephone channel flag that is not yes or no
    [Tags]    scope:voting_channels
    [Template]    An event with this setting is refused by the import task
    event    voting_channels.telephone    "robot-yes-telephone"    Error inserting election event    invalid type: string "robot-yes-telephone", expected a boolean

The import refuses a paper channel flag that is not yes or no
    [Tags]    scope:voting_channels
    [Template]    An event with this setting is refused by the import task
    event    voting_channels.paper    "robot-yes-paper"    Error inserting election event    invalid type: string "robot-yes-paper", expected a boolean

The import refuses a candidate disabled flag that is not yes or no
    [Tags]    scope:candidate.presentation
    [Template]    An event with this setting is refused by the import task
    candidate Alice    presentation.is_disabled    "robot-yes-disabled"    Error inserting candidates    invalid type: string "robot-yes-disabled", expected a boolean

The import refuses a candidate category list flag that is not yes or no
    [Tags]    scope:candidate.presentation
    [Template]    An event with this setting is refused by the import task
    candidate Alice    presentation.is_category_list    "robot-yes-category"    Error inserting candidates    invalid type: string "robot-yes-category", expected a boolean

The import refuses a candidate explicit blank flag that is not yes or no
    [Tags]    scope:candidate.presentation
    [Template]    An event with this setting is refused by the import task
    candidate Alice    presentation.is_explicit_blank    "robot-yes-blank"    Error inserting candidates    invalid type: string "robot-yes-blank", expected a boolean

The import refuses a candidate explicit invalid flag that is not yes or no
    [Tags]    scope:candidate.presentation
    [Template]    An event with this setting is refused by the import task
    candidate Alice    presentation.is_explicit_invalid    "robot-yes-invalid"    Error inserting candidates    invalid type: string "robot-yes-invalid", expected a boolean

The import refuses a candidate write-in flag that is not yes or no
    [Tags]    scope:candidate.presentation
    [Template]    An event with this setting is refused by the import task
    candidate Alice    presentation.is_write_in    "robot-yes-write-in"    Error inserting candidates    invalid type: string "robot-yes-write-in", expected a boolean

The import refuses a candidate position written as words
    [Tags]    scope:candidate.presentation
    [Template]    An event with this setting is refused by the import task
    candidate Alice    presentation.sort_order    "robot-first"    Error inserting candidates    invalid type: string "robot-first", expected i64

The import refuses a candidate position with a fraction
    [Tags]    scope:candidate.presentation
    [Template]    An event with this setting is refused by the import task
    candidate Alice    presentation.sort_order    1.5    Error inserting candidates    invalid type: floating point `1.5`, expected i64

The import refuses candidate names that are not translations
    [Tags]    scope:candidate.presentation
    [Template]    An event with this setting is refused by the import task
    candidate Alice    presentation.i18n    "robot-candidate-title"    Error inserting candidates    invalid type: string "robot-candidate-title", expected a map

The import refuses candidate links given as one text
    [Tags]    scope:candidate.presentation
    [Template]    An event with this setting is refused by the import task
    candidate Alice    presentation.urls    "robot-link"    Error inserting candidates    invalid type: string "robot-link", expected a sequence

The import refuses a candidate link without an address
    [Tags]    scope:candidate.presentation.urls
    [Template]    An event with this setting is refused by the import task
    candidate Alice    presentation.urls    [{"title": "robot-no-address", "is_image": false}]    Error inserting candidates    missing field `url`

The import refuses a candidate link without the image flag
    [Tags]    scope:candidate.presentation.urls
    [Template]    An event with this setting is refused by the import task
    candidate Alice    presentation.urls    [{"url": "https://example.invalid/robot/no-flag"}]    Error inserting candidates    missing field `is_image`

The import refuses a candidate link image flag that is not yes or no
    [Tags]    scope:candidate.presentation.urls
    [Template]    An event with this setting is refused by the import task
    candidate Alice    presentation.urls    [{"url": "https://example.invalid/robot/x", "is_image": "robot-yes-image"}]    Error inserting candidates    invalid type: string "robot-yes-image", expected a boolean

The import refuses a candidate link kind that is not text
    [Tags]    scope:candidate.presentation.urls
    [Template]    An event with this setting is refused by the import task
    candidate Alice    presentation.urls    [{"url": "https://example.invalid/robot/x", "kind": 4406, "is_image": false}]    Error inserting candidates    invalid type: integer `4406`, expected a string

The import refuses a candidate link title that is not text
    [Tags]    scope:candidate.presentation.urls
    [Template]    An event with this setting is refused by the import task
    candidate Alice    presentation.urls    [{"url": "https://example.invalid/robot/x", "title": 4407, "is_image": false}]    Error inserting candidates    invalid type: integer `4407`, expected a string

The import refuses an archive flag that is not yes or no
    [Tags]    scope:event
    [Template]    An event with this setting is refused when the file is checked
    event    is_archived    "robot-yes-archived"    invalid type: string "robot-yes-archived", expected a boolean

The import refuses an audit flag that is not yes or no
    [Tags]    scope:event
    [Template]    An event with this setting is refused when the file is checked
    event    is_audit    "robot-yes-audit"    invalid type: string "robot-yes-audit", expected a boolean

The import refuses a candidate visibility flag that is not yes or no
    [Tags]    scope:candidate
    [Template]    An event with this setting is refused when the file is checked
    candidate Alice    is_public    "robot-yes-public"    invalid type: string "robot-yes-public", expected a boolean

The import refuses an event file without an encryption protocol
    [Tags]    scope:event
    [Template]    NONE
    Given a synthetic election event with 1 eligible voters
    And the fixture leaves out the event setting "encryption_protocol"
    When importing the election event should be refused
    Then the import refusal should report "missing field `encryption_protocol`"
    And no election event from this case should be stored

# OVCS-only event settings (sequent-core election_config and ballot.rs on OVCS, absent on release
# 10.1). Values harvest's file check refuses carry its reason; the others are refused by the
# import task with serde's reason, as above.

The import refuses an unknown electoral log signer
    [Tags]    scope:event.presentation    product:ovcs
    [Template]    An event with this setting is refused when the file is checked
    event    presentation.electoral_log_signer_policy    "robot-signer"    'robot-signer' is not a valid electoral_log_signer_policy; expected one of software, external

The import refuses an unknown screen capture policy
    [Tags]    scope:event.presentation    product:ovcs
    [Template]    An event with this setting is refused when the file is checked
    event    presentation.screen_capture_policy    "robot-capture"    'robot-capture' is not a valid screen_capture_policy; expected one of disabled, warn, warn-and-mask

The import refuses an unknown ballot identity mode
    [Tags]    scope:event.presentation    product:ovcs
    [Template]    An event with this setting is refused when the file is checked
    event    presentation.ballot_identity    "robot-identity"    is not a valid ballot_identity; expected one of voter-id, pseudonym

The import refuses an unknown receipt policy
    [Tags]    scope:event.presentation.receipts    product:ovcs
    [Template]    An event with this setting is refused when the file is checked
    event    presentation.receipts    {"policy": "robot-receipts"}    unknown variant `robot-receipts`, expected `disabled` or `signed-by-ballot-box`

The import refuses an unknown ballot check period policy
    [Tags]    scope:event.presentation.receipts    product:ovcs
    [Template]    An event with this setting is refused when the file is checked
    event    presentation.receipts    {"policy": "disabled", "checks_period_policy": "robot-period"}    unknown variant `robot-period`, expected `unlimited` or `until-date`

The import refuses a ballot check period until a date without the date
    [Tags]    scope:event.presentation.receipts    product:ovcs
    [Template]    An event with this setting is refused when the file is checked
    event    presentation.receipts    {"policy": "disabled", "checks_period_policy": "until-date"}    checks_available_until is required with the until-date checks period policy

The import refuses a ballot check end that is not a date and time with an offset
    [Tags]    scope:event.presentation.receipts    product:ovcs
    [Template]    An event with this setting is refused when the file is checked
    event    presentation.receipts    {"policy": "disabled", "checks_period_policy": "until-date", "checks_available_until": "robot-tomorrow"}    checks_available_until is not a date and time with an offset

The import refuses an unknown audio instructions policy
    [Tags]    scope:event.presentation    product:ovcs
    [Template]    An event with this setting is refused by the import task
    event    presentation.audio_instructions_policy    "robot-audio"    Error inserting election event    unknown variant `robot-audio`, expected one of `disabled`, `recorded`, `recorded-or-synthesized`

The import refuses an unknown voter accessibility settings policy
    [Tags]    scope:event.presentation    product:ovcs
    [Template]    An event with this setting is refused by the import task
    event    presentation.voter_accessibility_settings_policy    "robot-access"    Error inserting election event    unknown variant `robot-access`, expected `disabled` or `enabled`

The import refuses an unknown ballot box seal policy
    [Tags]    scope:event.presentation    product:ovcs
    [Template]    An event with this setting is refused by the import task
    event    presentation.ballot_box_seal_policy    "robot-seal"    Error inserting election event    unknown variant `robot-seal`, expected `do-not-seal` or `seal-at-close`

The import refuses an unknown seal record policy
    [Tags]    scope:event.presentation    product:ovcs
    [Template]    An event with this setting is refused by the import task
    event    presentation.ballot_box_seal_record_policy    "robot-record"    Error inserting election event    unknown variant `robot-record`, expected `restricted` or `public`

The import refuses an unknown ballot tracker policy
    [Tags]    scope:event.presentation    product:ovcs
    [Template]    An event with this setting is refused by the import task
    event    presentation.ballot_tracker_policy    "robot-tracker"    Error inserting election event    unknown variant `robot-tracker`, expected `style-bound` or `allow-legacy`

The import refuses an unknown batch anonymity policy
    [Tags]    scope:event.presentation    product:ovcs
    [Template]    An event with this setting is refused by the import task
    event    presentation.batch_anonymity_policy    "robot-batches"    Error inserting election event    unknown variant `robot-batches`, expected `warn` or `refuse`

The import refuses an unknown voter file integrity policy
    [Tags]    scope:event.presentation    product:ovcs
    [Template]    An event with this setting is refused by the import task
    event    presentation.file_integrity_policy    "robot-integrity"    Error inserting election event    unknown variant `robot-integrity`, expected `OPTIONAL` or `REQUIRED_SHA256`

The import refuses an unknown network data policy
    [Tags]    scope:event.presentation    product:ovcs
    [Template]    An event with this setting is refused by the import task
    event    presentation.network_data_policy    "robot-network"    Error inserting election event    unknown variant `robot-network`, expected `forensic-store` or `do-not-store`

The import refuses an unknown log time zone policy
    [Tags]    scope:event.presentation.timezones    product:ovcs
    [Template]    An event with this setting is refused by the import task
    event    presentation.timezones    {"configured": ["UTC"], "primary": "UTC", "logs": "robot-logs"}    Error inserting election event    unknown variant `robot-logs`, expected `primary` or `election`

The import refuses time zones without a primary one
    [Tags]    scope:event.presentation.timezones    product:ovcs
    [Template]    An event with this setting is refused by the import task
    event    presentation.timezones    {"configured": ["UTC"]}    Error inserting election event    missing field `primary`

The import refuses configured time zones given as one text
    [Tags]    scope:event.presentation.timezones    product:ovcs
    [Template]    An event with this setting is refused by the import task
    event    presentation.timezones    {"configured": "UTC", "primary": "UTC"}    Error inserting election event    invalid type: string "UTC", expected a sequence

The import refuses an unknown initialization scope
    [Tags]    scope:event.presentation.lifecycle_policies    product:ovcs
    [Template]    An event with this setting is refused by the import task
    event    presentation.lifecycle_policies    {"initialization_scope": "robot-scope"}    Error inserting election event    unknown variant `robot-scope`, expected one of `post`, `event`, `post-and-country`

The import refuses an unknown unsigned scheduled close policy
    [Tags]    scope:event.presentation.lifecycle_policies    product:ovcs
    [Template]    An event with this setting is refused by the import task
    event    presentation.lifecycle_policies    {"unsigned_scheduled_close": "robot-close"}    Error inserting election event    unknown variant `robot-close`, expected `refuse` or `run-as-system`

A pseudonymous event without signed ballot-box receipts is refused
    [Documentation]    sequent-core election_config/validate.rs check_ballot_identity. The matched
    ...                accepted combination is in ballot-box-and-privacy-policies.robot.
    [Tags]    scope:event.presentation    scope:event.presentation.receipts    product:ovcs
    [Template]    NONE
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.ballot_identity" is "pseudonym"
    And the event setting "presentation.voter_signing_policy" is "with-signature"
    And the event setting "presentation.receipts" is {"policy": "disabled"}
    When importing the election event should be refused
    Then the import refusal should report "a pseudonymous event needs receipts.policy signed-by-ballot-box"
    And no election event from this case should be stored

A pseudonymous event without voter signatures is refused
    [Tags]    scope:event.presentation    product:ovcs
    [Template]    NONE
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.ballot_identity" is "pseudonym"
    And the event setting "presentation.voter_signing_policy" is "no-signature"
    And the event setting "presentation.receipts" is {"policy": "signed-by-ballot-box"}
    When importing the election event should be refused
    Then the import refusal should report "a pseudonymous event needs voter_signing_policy with-signature or with-credential"
    And no election event from this case should be stored

A pseudonymous event that takes telephone votes is refused
    [Tags]    scope:event.presentation    scope:voting_channels    product:ovcs
    [Template]    NONE
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.ballot_identity" is "pseudonym"
    And the event setting "presentation.voter_signing_policy" is "with-signature"
    And the event setting "presentation.receipts" is {"policy": "signed-by-ballot-box"}
    And the event setting "voting_channels.telephone" is true
    When importing the election event should be refused
    Then the import refusal should report "a pseudonymous event cannot take telephone votes, which carry no voter signature"
    And no election event from this case should be stored

A candidate picture whose address does not name its document is refused
    [Documentation]    Harvest's file check refuses an image link that does not name the candidate's
    ...                image document (sequent-core election_config/validate.rs:612-690, check_images).
    ...                The accepted counterpart is configured event A, whose Alice link names
    ...                robot-image-alice (candidates.robot).
    [Tags]    scope:candidate    scope:candidate.presentation.urls    product:ovcs
    [Template]    NONE
    Given a synthetic election event with 1 eligible voters
    And the candidate Alice setting "image_document_id" is "robot-image-alice"
    And the candidate Alice setting "presentation.urls" is [{"url": "https://example.invalid/robot/robot-image-other/alice.png", "kind": "image", "title": "Alice portrait", "is_image": true}]
    When importing the election event should be refused
    Then the import refusal should report "which does not name the document 'robot-image-alice' beside it"
    And no election event from this case should be stored
