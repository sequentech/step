# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    An administrator who imports an event file with a value the release does not accept
...              gets the import refused, and no event is created. Each case changes exactly one
...              setting of the exported fixture and imports it through step-cli.
...
...              Most values pass harvest's check of the file and are refused by the import task, when
...              windmill writes the event and its candidates through the typed release structs
...              (sequent-core types/hasura/extra.rs:34-110, from windmill postgres/election_event.rs:53
...              and postgres/candidate.rs:96). The task log then names only the step that failed:
...              windmill wraps the error with anyhow! and Display (windmill
...              services/import/import_election_event.rs:2087), which drops serde's reason, and
...              step-cli says only that the task failed (step-cli commands/import_election_event.rs:63).
...              These cases check that refusal and that nothing was stored; the reason each value is
...              refused is shown by the same release structs in settings-refused-by-ballot-builder.robot.
...              A few values fail harvest's own check of the file (harvest
...              src/routes/insert_election_event.rs:278-308), whose answer step-cli prints with the
...              reason; those cases check it.
Library          ../common/BatteryElection.py
Library          EventContracts.py
Test Teardown    Remove the local fixture and CLI session
Test Timeout     5 minutes
Test Tags        lane-stack    expected-refusal    layer:expected-refusal

*** Keywords ***
An event with this setting is refused by the import task
    [Arguments]    ${owner}    ${setting}    ${value}
    Given a synthetic election event with 1 eligible voters
    And the ${owner} setting "${setting}" is ${value}
    When importing the election event should be refused
    Then the import task should have failed
    And no election event from this case should be stored

An event with this setting is refused when the file is checked
    [Arguments]    ${owner}    ${setting}    ${value}    ${reason}
    Given a synthetic election event with 1 eligible voters
    And the ${owner} setting "${setting}" is ${value}
    When importing the election event should be refused
    Then the failed import should report "${reason}"
    And no election event from this case should be stored

*** Test Cases ***

The import refuses an unknown election order
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.elections_order    "robot-shuffled"

The import refuses an unknown ceremonies policy
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.ceremonies_policy    "robot-ceremonies"

The import refuses an unknown contest encryption policy
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.contest_encryption_policy    "robot-encryption"

The import refuses an unknown decoded ballot inclusion policy
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.decoded_ballot_inclusion_policy    "robot-inclusion"

The import refuses an unknown delegated voting policy
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.delegated_voting_policy    "robot-delegation"

The import refuses an unknown enrollment policy
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.enrollment    "robot-enrollment"

The import refuses an unknown one-time password policy
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.otp    "robot-otp"

The import refuses an unknown key ceremony policy
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.keys_ceremony_policy    "robot-keys"

The import refuses a key ceremony policy written in lower case
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.keys_ceremony_policy    "election-event"

The import refuses an unknown lockdown state
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.locked_down    "robot-lock"

The import refuses an unknown publish policy
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.publish_policy    "robot-publish"

The import refuses an unknown cast vote log policy
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.show_cast_vote_logs    "robot-logs"

The import refuses an unknown voter certificate policy
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.voter_certificate_policy    "robot-certificates"

The import refuses the credential signing policy, which this release does not offer
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.voter_signing_policy    "with-credential"

The import refuses an unknown weighted voting policy
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.weighted_voting_policy    "robot-weights"

The import refuses an unknown date format
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.voting_portal_datetime_format    "robot-calendar"

The import refuses a profile setting that is not yes or no
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.show_user_profile    "robot-yes-profile"

The import refuses an election list setting that is not yes or no
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.skip_election_list    "robot-yes-skip"

The import refuses event titles that are not translations
    [Tags]    scope:event.presentation
    [Template]    An event with this setting is refused by the import task
    event    presentation.i18n    "robot-title"

The import refuses a custom sign-in address that is not text
    [Tags]    scope:event.presentation.custom_urls
    [Template]    An event with this setting is refused by the import task
    event    presentation.custom_urls.login    4401

The import refuses a custom enrollment address that is not text
    [Tags]    scope:event.presentation.custom_urls
    [Template]    An event with this setting is refused by the import task
    event    presentation.custom_urls.enrollment    4402

The import refuses a custom SAML address that is not text
    [Tags]    scope:event.presentation.custom_urls
    [Template]    An event with this setting is refused by the import task
    event    presentation.custom_urls.saml    4403

The import refuses an unknown support materials policy
    [Tags]    scope:event.presentation.materials
    [Template]    An event with this setting is refused by the import task
    event    presentation.materials.policy    "robot-materials"

The import refuses an unknown countdown policy
    [Tags]    scope:event.presentation.voting_portal_countdown_policy
    [Template]    An event with this setting is refused by the import task
    event    presentation.voting_portal_countdown_policy    {"policy": "robot-countdown"}

The import refuses a countdown that starts after closing time
    [Tags]    scope:event.presentation.voting_portal_countdown_policy
    [Template]    An event with this setting is refused by the import task
    event    presentation.voting_portal_countdown_policy    {"policy": "COUNTDOWN", "countdown_anticipation_secs": -4404}

The import refuses a countdown alert time written as words
    [Tags]    scope:event.presentation.voting_portal_countdown_policy
    [Template]    An event with this setting is refused by the import task
    event    presentation.voting_portal_countdown_policy    {"policy": "COUNTDOWN_WITH_ALERT", "countdown_alert_anticipation_secs": "robot-a-minute"}

The import refuses an unknown language detection policy
    [Tags]    scope:presentation.language_conf
    [Template]    An event with this setting is refused by the import task
    event    presentation.language_conf    {"enabled_language_codes": ["en"], "default_language_code": "en", "language_detection_policy": "robot-detect"}

The import refuses offered languages given as one text
    [Tags]    scope:presentation.language_conf
    [Template]    An event with this setting is refused by the import task
    event    presentation.language_conf    {"enabled_language_codes": "robot-en", "default_language_code": "en"}

The import refuses a default language that is not text
    [Tags]    scope:presentation.language_conf
    [Template]    An event with this setting is refused by the import task
    event    presentation.language_conf    {"enabled_language_codes": ["en"], "default_language_code": 4405}

The import refuses an online channel flag that is not yes or no
    [Tags]    scope:voting_channels
    [Template]    An event with this setting is refused by the import task
    event    voting_channels.online    "robot-yes-online"

The import refuses a kiosk channel flag that is not yes or no
    [Tags]    scope:voting_channels
    [Template]    An event with this setting is refused by the import task
    event    voting_channels.kiosk    "robot-yes-kiosk"

The import refuses a telephone channel flag that is not yes or no
    [Tags]    scope:voting_channels
    [Template]    An event with this setting is refused by the import task
    event    voting_channels.telephone    "robot-yes-telephone"

The import refuses a paper channel flag that is not yes or no
    [Tags]    scope:voting_channels
    [Template]    An event with this setting is refused by the import task
    event    voting_channels.paper    "robot-yes-paper"

The import refuses a candidate disabled flag that is not yes or no
    [Tags]    scope:candidate.presentation
    [Template]    An event with this setting is refused by the import task
    candidate Alice    presentation.is_disabled    "robot-yes-disabled"

The import refuses a candidate category list flag that is not yes or no
    [Tags]    scope:candidate.presentation
    [Template]    An event with this setting is refused by the import task
    candidate Alice    presentation.is_category_list    "robot-yes-category"

The import refuses a candidate explicit blank flag that is not yes or no
    [Tags]    scope:candidate.presentation
    [Template]    An event with this setting is refused by the import task
    candidate Alice    presentation.is_explicit_blank    "robot-yes-blank"

The import refuses a candidate explicit invalid flag that is not yes or no
    [Tags]    scope:candidate.presentation
    [Template]    An event with this setting is refused by the import task
    candidate Alice    presentation.is_explicit_invalid    "robot-yes-invalid"

The import refuses a candidate write-in flag that is not yes or no
    [Tags]    scope:candidate.presentation
    [Template]    An event with this setting is refused by the import task
    candidate Alice    presentation.is_write_in    "robot-yes-write-in"

The import refuses a candidate position written as words
    [Tags]    scope:candidate.presentation
    [Template]    An event with this setting is refused by the import task
    candidate Alice    presentation.sort_order    "robot-first"

The import refuses a candidate position with a fraction
    [Tags]    scope:candidate.presentation
    [Template]    An event with this setting is refused by the import task
    candidate Alice    presentation.sort_order    1.5

The import refuses candidate names that are not translations
    [Tags]    scope:candidate.presentation
    [Template]    An event with this setting is refused by the import task
    candidate Alice    presentation.i18n    "robot-candidate-title"

The import refuses candidate links given as one text
    [Tags]    scope:candidate.presentation
    [Template]    An event with this setting is refused by the import task
    candidate Alice    presentation.urls    "robot-link"

The import refuses a candidate link without an address
    [Tags]    scope:candidate.presentation.urls
    [Template]    An event with this setting is refused by the import task
    candidate Alice    presentation.urls    [{"title": "robot-no-address", "is_image": false}]

The import refuses a candidate link without the image flag
    [Tags]    scope:candidate.presentation.urls
    [Template]    An event with this setting is refused by the import task
    candidate Alice    presentation.urls    [{"url": "https://example.invalid/robot/no-flag"}]

The import refuses a candidate link image flag that is not yes or no
    [Tags]    scope:candidate.presentation.urls
    [Template]    An event with this setting is refused by the import task
    candidate Alice    presentation.urls    [{"url": "https://example.invalid/robot/x", "is_image": "robot-yes-image"}]

The import refuses a candidate link kind that is not text
    [Tags]    scope:candidate.presentation.urls
    [Template]    An event with this setting is refused by the import task
    candidate Alice    presentation.urls    [{"url": "https://example.invalid/robot/x", "kind": 4406, "is_image": false}]

The import refuses a candidate link title that is not text
    [Tags]    scope:candidate.presentation.urls
    [Template]    An event with this setting is refused by the import task
    candidate Alice    presentation.urls    [{"url": "https://example.invalid/robot/x", "title": 4407, "is_image": false}]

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
    Then the failed import should report "missing field `encryption_protocol`"
    And no election event from this case should be stored
