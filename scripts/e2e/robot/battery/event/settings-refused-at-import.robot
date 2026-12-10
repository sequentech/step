# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    An administrator who imports an event file with a value the release does not accept
...              gets the import refused, with the reason in the import task, and no event is created.
...              Each case changes exactly one setting of the exported fixture and imports it through
...              step-cli. The values are synthetic and recognisable, so the reason names this case.
Library          ../common/BatteryElection.py
Library          EventContracts.py
Test Template    An event with this setting is refused at import
Test Teardown    Remove the local fixture and CLI session
Test Tags        lane-stack    expected-refusal    layer:expected-refusal

*** Keywords ***
An event with this setting is refused at import
    [Arguments]    ${owner}    ${setting}    ${value}    ${reason}
    Given a synthetic election event with 1 eligible voters
    And the ${owner} setting "${setting}" is ${value}
    When importing the election event should be refused
    Then the failed import should report "${reason}"
    And no election event from this case should be stored

*** Test Cases ***    OWNER    SETTING    VALUE    REASON
The import refuses an unknown election order
    [Tags]    scope:event.presentation
    event    presentation.elections_order    "robot-shuffled"    unknown variant `robot-shuffled`, expected one of `random`, `custom`, `alphabetical`
The import refuses an unknown automatic recount policy
    [Tags]    scope:event.presentation
    event    presentation.automatic_recount_policy    "robot-sometimes"    unknown variant `robot-sometimes`, expected `enabled` or `disabled`
The import refuses an unknown ceremonies policy
    [Tags]    scope:event.presentation
    event    presentation.ceremonies_policy    "robot-ceremonies"    unknown variant `robot-ceremonies`, expected `manual-ceremonies` or `automated-ceremonies`
The import refuses an unknown contest encryption policy
    [Tags]    scope:event.presentation
    event    presentation.contest_encryption_policy    "robot-encryption"    unknown variant `robot-encryption`, expected `multiple-contests` or `single-contest`
The import refuses an unknown decoded ballot inclusion policy
    [Tags]    scope:event.presentation
    event    presentation.decoded_ballot_inclusion_policy    "robot-inclusion"    unknown variant `robot-inclusion`, expected `included` or `not-included`
The import refuses an unknown delegated voting policy
    [Tags]    scope:event.presentation
    event    presentation.delegated_voting_policy    "robot-delegation"    unknown variant `robot-delegation`, expected `disabled` or `enabled`
The import refuses an unknown enrollment policy
    [Tags]    scope:event.presentation
    event    presentation.enrollment    "robot-enrollment"    unknown variant `robot-enrollment`, expected `enabled` or `disabled`
The import refuses an unknown one-time password policy
    [Tags]    scope:event.presentation
    event    presentation.otp    "robot-otp"    unknown variant `robot-otp`, expected `enabled` or `disabled`
The import refuses an unknown key ceremony policy
    [Tags]    scope:event.presentation
    event    presentation.keys_ceremony_policy    "robot-keys"    unknown variant `robot-keys`, expected `ELECTION_EVENT` or `ELECTION`
The import refuses a key ceremony policy written in lower case
    [Tags]    scope:event.presentation
    event    presentation.keys_ceremony_policy    "election-event"    unknown variant `election-event`, expected `ELECTION_EVENT` or `ELECTION`
The import refuses an unknown lockdown state
    [Tags]    scope:event.presentation
    event    presentation.locked_down    "robot-lock"    unknown variant `robot-lock`, expected `locked-down` or `not-locked-down`
The import refuses an unknown publish policy
    [Tags]    scope:event.presentation
    event    presentation.publish_policy    "robot-publish"    unknown variant `robot-publish`, expected `always` or `after-lockdown`
The import refuses an unknown cast vote log policy
    [Tags]    scope:event.presentation
    event    presentation.show_cast_vote_logs    "robot-logs"    unknown variant `robot-logs`, expected `show-logs-tab` or `hide-logs-tab`
The import refuses an unknown voter certificate policy
    [Tags]    scope:event.presentation
    event    presentation.voter_certificate_policy    "robot-certificates"    unknown variant `robot-certificates`, expected `disabled` or `enabled`
The import refuses the credential signing policy, which this release does not offer
    [Tags]    scope:event.presentation
    event    presentation.voter_signing_policy    "with-credential"    unknown variant `with-credential`, expected `no-signature` or `with-signature`
The import refuses an unknown weighted voting policy
    [Tags]    scope:event.presentation
    event    presentation.weighted_voting_policy    "robot-weights"    unknown variant `robot-weights`, expected one of `disabled-weighted-voting`, `areas-weighted-voting`, `voters-weighted-voting`
The import refuses an unknown date format
    [Tags]    scope:event.presentation
    event    presentation.voting_portal_datetime_format    "robot-calendar"    unknown variant `robot-calendar`, expected one of `legacy-gb-24h`, `iso-local`, `us-12h`, `locale-medium`, `date-only`, `custom`
The import refuses a profile setting that is not yes or no
    [Tags]    scope:event.presentation
    event    presentation.show_user_profile    "robot-yes-profile"    invalid type: string "robot-yes-profile", expected a boolean
The import refuses an election list setting that is not yes or no
    [Tags]    scope:event.presentation
    event    presentation.skip_election_list    "robot-yes-skip"    invalid type: string "robot-yes-skip", expected a boolean
The import refuses event titles that are not translations
    [Tags]    scope:event.presentation
    event    presentation.i18n    "robot-title"    invalid type: string "robot-title", expected a map
The import refuses a custom sign-in address that is not text
    [Tags]    scope:event.presentation.custom_urls
    event    presentation.custom_urls.login    4401    invalid type: integer `4401`, expected a string
The import refuses a custom enrollment address that is not text
    [Tags]    scope:event.presentation.custom_urls
    event    presentation.custom_urls.enrollment    4402    invalid type: integer `4402`, expected a string
The import refuses a custom SAML address that is not text
    [Tags]    scope:event.presentation.custom_urls
    event    presentation.custom_urls.saml    4403    invalid type: integer `4403`, expected a string
The import refuses an unknown support materials policy
    [Tags]    scope:event.presentation.materials
    event    presentation.materials.policy    "robot-materials"    unknown variant `robot-materials`, expected one of `off`, `optional`, `mandatory_for_voting`
The import refuses an unknown countdown policy
    [Tags]    scope:event.presentation.voting_portal_countdown_policy
    event    presentation.voting_portal_countdown_policy    {"policy": "robot-countdown"}    unknown variant `robot-countdown`, expected one of `NO_COUNTDOWN`, `COUNTDOWN`, `COUNTDOWN_WITH_ALERT`
The import refuses a countdown that starts after closing time
    [Tags]    scope:event.presentation.voting_portal_countdown_policy
    event    presentation.voting_portal_countdown_policy    {"policy": "COUNTDOWN", "countdown_anticipation_secs": -4404}    invalid value: integer `-4404`, expected u64
The import refuses a countdown alert time written as words
    [Tags]    scope:event.presentation.voting_portal_countdown_policy
    event    presentation.voting_portal_countdown_policy    {"policy": "COUNTDOWN_WITH_ALERT", "countdown_alert_anticipation_secs": "robot-a-minute"}    invalid type: string "robot-a-minute", expected u64
The import refuses an unknown language detection policy
    [Tags]    scope:presentation.language_conf
    event    presentation.language_conf    {"enabled_language_codes": ["en"], "default_language_code": "en", "language_detection_policy": "robot-detect"}    unknown variant `robot-detect`, expected `browser-detect` or `force-default`
The import refuses offered languages given as one text
    [Tags]    scope:presentation.language_conf
    event    presentation.language_conf    {"enabled_language_codes": "robot-en", "default_language_code": "en"}    invalid type: string "robot-en", expected a sequence
The import refuses a default language that is not text
    [Tags]    scope:presentation.language_conf
    event    presentation.language_conf    {"enabled_language_codes": ["en"], "default_language_code": 4405}    invalid type: integer `4405`, expected a string
The import refuses an online channel flag that is not yes or no
    [Tags]    scope:voting_channels
    event    voting_channels.online    "robot-yes-online"    invalid type: string "robot-yes-online", expected a boolean
The import refuses a kiosk channel flag that is not yes or no
    [Tags]    scope:voting_channels
    event    voting_channels.kiosk    "robot-yes-kiosk"    invalid type: string "robot-yes-kiosk", expected a boolean
The import refuses a telephone channel flag that is not yes or no
    [Tags]    scope:voting_channels
    event    voting_channels.telephone    "robot-yes-telephone"    invalid type: string "robot-yes-telephone", expected a boolean
The import refuses a paper channel flag that is not yes or no
    [Tags]    scope:voting_channels
    event    voting_channels.paper    "robot-yes-paper"    invalid type: string "robot-yes-paper", expected a boolean
The import refuses an archive flag that is not yes or no
    [Tags]    scope:event
    event    is_archived    "robot-yes-archived"    invalid type: string "robot-yes-archived", expected a boolean
The import refuses an audit flag that is not yes or no
    [Tags]    scope:event
    event    is_audit    "robot-yes-audit"    invalid type: string "robot-yes-audit", expected a boolean
The import refuses a candidate disabled flag that is not yes or no
    [Tags]    scope:candidate.presentation
    candidate Alice    presentation.is_disabled    "robot-yes-disabled"    invalid type: string "robot-yes-disabled", expected a boolean
The import refuses a candidate category list flag that is not yes or no
    [Tags]    scope:candidate.presentation
    candidate Alice    presentation.is_category_list    "robot-yes-category"    invalid type: string "robot-yes-category", expected a boolean
The import refuses a candidate explicit blank flag that is not yes or no
    [Tags]    scope:candidate.presentation
    candidate Alice    presentation.is_explicit_blank    "robot-yes-blank"    invalid type: string "robot-yes-blank", expected a boolean
The import refuses a candidate explicit invalid flag that is not yes or no
    [Tags]    scope:candidate.presentation
    candidate Alice    presentation.is_explicit_invalid    "robot-yes-invalid"    invalid type: string "robot-yes-invalid", expected a boolean
The import refuses a candidate write-in flag that is not yes or no
    [Tags]    scope:candidate.presentation
    candidate Alice    presentation.is_write_in    "robot-yes-write-in"    invalid type: string "robot-yes-write-in", expected a boolean
The import refuses a candidate position written as words
    [Tags]    scope:candidate.presentation
    candidate Alice    presentation.sort_order    "robot-first"    invalid type: string "robot-first", expected i64
The import refuses a candidate position with a fraction
    [Tags]    scope:candidate.presentation
    candidate Alice    presentation.sort_order    1.5    invalid type: floating point `1.5`, expected i64
The import refuses candidate names that are not translations
    [Tags]    scope:candidate.presentation
    candidate Alice    presentation.i18n    "robot-candidate-title"    invalid type: string "robot-candidate-title", expected a map
The import refuses candidate links given as one text
    [Tags]    scope:candidate.presentation
    candidate Alice    presentation.urls    "robot-link"    invalid type: string "robot-link", expected a sequence
The import refuses a candidate link without an address
    [Tags]    scope:candidate.presentation.urls
    candidate Alice    presentation.urls    [{"title": "robot-no-address", "is_image": false}]    missing field `url`
The import refuses a candidate link without the image flag
    [Tags]    scope:candidate.presentation.urls
    candidate Alice    presentation.urls    [{"url": "https://example.invalid/robot/no-flag"}]    missing field `is_image`
The import refuses a candidate link image flag that is not yes or no
    [Tags]    scope:candidate.presentation.urls
    candidate Alice    presentation.urls    [{"url": "https://example.invalid/robot/x", "is_image": "robot-yes-image"}]    invalid type: string "robot-yes-image", expected a boolean
The import refuses a candidate link kind that is not text
    [Tags]    scope:candidate.presentation.urls
    candidate Alice    presentation.urls    [{"url": "https://example.invalid/robot/x", "kind": 4406, "is_image": false}]    invalid type: integer `4406`, expected a string
The import refuses a candidate link title that is not text
    [Tags]    scope:candidate.presentation.urls
    candidate Alice    presentation.urls    [{"url": "https://example.invalid/robot/x", "title": 4407, "is_image": false}]    invalid type: integer `4407`, expected a string
The import refuses a candidate visibility flag that is not yes or no
    [Tags]    scope:candidate
    candidate Alice    is_public    "robot-yes-public"    invalid type: string "robot-yes-public", expected a boolean

The import refuses an event file without an encryption protocol
    [Tags]    scope:event
    [Template]    NONE
    Given a synthetic election event with 1 eligible voters
    And the fixture leaves out the event setting "encryption_protocol"
    When importing the election event should be refused
    Then the failed import should report "missing field `encryption_protocol`"
    And no election event from this case should be stored
