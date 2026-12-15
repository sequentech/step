# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Why the product refuses each event and candidate setting that
...              settings-refused-at-import.robot shows refused by the import task, read without a
...              stack: sequent-core
...              create_ballot_style, run on the exported fixture through the battery_rules example,
...              parses the event presentation as ElectionEventPresentation and each candidate
...              presentation as CandidatePresentation, the structs the import validates with
...              (sequent-core types/hasura/extra.rs:34-110), and reports serde's reason. On OVCS the
...              import task's log keeps that reason too (the import suite checks it), so these cases
...              show the same structs give the same reason without a stack. Release 10.1's task log
...              drops it (windmill services/import/import_election_event.rs:2087), so on 10.1 these
...              cases are the only record of the reason. They are not an
...              observation of the import or of windmill's publication service. Event channel flags
...              are not read by the ballot style builder, so their reason has no case here.
Resource         ../election/election.resource
Library          BallotBuilderRefusals.py
Test Template    The ballot style builder refuses the setting
Test Tags        lane-core    core-refusal-reason    layer:core-library

*** Keywords ***
The ballot style builder refuses the setting
    [Arguments]    ${owner}    ${setting}    ${value}    ${reason}
    Given a council contest with the candidates Alice, Bob and Carol
    And Run Keyword    ${owner} setting ${setting} is ${value}
    When the ballot style is built
    Then the ballot style builder should refuse it because "${reason}"

*** Test Cases ***    OWNER    SETTING    VALUE    REASON

The ballot style builder refuses an unknown election order
    [Tags]    scope:event.presentation
    the event    presentation.elections_order    "robot-shuffled"    unknown variant `robot-shuffled`, expected one of `random`, `custom`, `alphabetical`

The ballot style builder refuses an unknown ceremonies policy
    [Tags]    scope:event.presentation
    the event    presentation.ceremonies_policy    "robot-ceremonies"    unknown variant `robot-ceremonies`, expected `manual-ceremonies` or `automated-ceremonies`

The ballot style builder refuses an unknown contest encryption policy
    [Tags]    scope:event.presentation
    the event    presentation.contest_encryption_policy    "robot-encryption"    unknown variant `robot-encryption`, expected `multiple-contests` or `single-contest`

The ballot style builder refuses an unknown decoded ballot inclusion policy
    [Tags]    scope:event.presentation
    the event    presentation.decoded_ballot_inclusion_policy    "robot-inclusion"    unknown variant `robot-inclusion`, expected `included` or `not-included`

The ballot style builder refuses an unknown delegated voting policy
    [Tags]    scope:event.presentation
    the event    presentation.delegated_voting_policy    "robot-delegation"    unknown variant `robot-delegation`, expected `disabled` or `enabled`

The ballot style builder refuses an unknown enrollment policy
    [Tags]    scope:event.presentation
    the event    presentation.enrollment    "robot-enrollment"    unknown variant `robot-enrollment`, expected `enabled` or `disabled`

The ballot style builder refuses an unknown one-time password policy
    [Tags]    scope:event.presentation
    the event    presentation.otp    "robot-otp"    unknown variant `robot-otp`, expected `enabled` or `disabled`

The ballot style builder refuses an unknown key ceremony policy
    [Tags]    scope:event.presentation
    the event    presentation.keys_ceremony_policy    "robot-keys"    unknown variant `robot-keys`, expected `ELECTION_EVENT` or `ELECTION`

The ballot style builder refuses a key ceremony policy written in lower case
    [Tags]    scope:event.presentation
    the event    presentation.keys_ceremony_policy    "election-event"    unknown variant `election-event`, expected `ELECTION_EVENT` or `ELECTION`

The ballot style builder refuses an unknown lockdown state
    [Tags]    scope:event.presentation
    the event    presentation.locked_down    "robot-lock"    unknown variant `robot-lock`, expected `locked-down` or `not-locked-down`

The ballot style builder refuses an unknown publish policy
    [Tags]    scope:event.presentation
    the event    presentation.publish_policy    "robot-publish"    unknown variant `robot-publish`, expected `always` or `after-lockdown`

The ballot style builder refuses an unknown cast vote log policy
    [Tags]    scope:event.presentation
    the event    presentation.show_cast_vote_logs    "robot-logs"    unknown variant `robot-logs`, expected `show-logs-tab` or `hide-logs-tab`

The ballot style builder refuses an unknown voter certificate policy
    [Tags]    scope:event.presentation
    the event    presentation.voter_certificate_policy    "robot-certificates"    unknown variant `robot-certificates`, expected `disabled` or `enabled`

The ballot style builder refuses an unknown voter signing policy
    [Tags]    scope:event.presentation    product:ovcs
    the event    presentation.voter_signing_policy    "robot-signing"    unknown variant `robot-signing`, expected one of `no-signature`, `with-signature`, `with-credential`

The ballot style builder refuses the credential signing policy where the product does not offer it
    [Documentation]    Release 10.1's VoterSigningPolicy has no credential variant (sequent-core ballot.rs).
    [Tags]    scope:event.presentation    product:release-10.1
    the event    presentation.voter_signing_policy    "with-credential"    unknown variant `with-credential`, expected `no-signature` or `with-signature`

The ballot style builder refuses an unknown weighted voting policy
    [Tags]    scope:event.presentation
    the event    presentation.weighted_voting_policy    "robot-weights"    unknown variant `robot-weights`, expected one of `disabled-weighted-voting`, `areas-weighted-voting`, `voters-weighted-voting`

The ballot style builder refuses an unknown date format
    [Tags]    scope:event.presentation
    the event    presentation.voting_portal_datetime_format    "robot-calendar"    unknown variant `robot-calendar`, expected one of `legacy-gb-24h`, `iso-local`, `us-12h`, `locale-medium`, `date-only`, `custom`

The ballot style builder refuses a profile setting that is not yes or no
    [Tags]    scope:event.presentation
    the event    presentation.show_user_profile    "robot-yes-profile"    invalid type: string "robot-yes-profile", expected a boolean

The ballot style builder refuses an election list setting that is not yes or no
    [Tags]    scope:event.presentation
    the event    presentation.skip_election_list    "robot-yes-skip"    invalid type: string "robot-yes-skip", expected a boolean

The ballot style builder refuses event titles that are not translations
    [Tags]    scope:event.presentation
    the event    presentation.i18n    "robot-title"    invalid type: string "robot-title", expected a map

The ballot style builder refuses a custom sign-in address that is not text
    [Tags]    scope:event.presentation.custom_urls
    the event    presentation.custom_urls.login    4401    invalid type: integer `4401`, expected a string

The ballot style builder refuses a custom enrollment address that is not text
    [Tags]    scope:event.presentation.custom_urls
    the event    presentation.custom_urls.enrollment    4402    invalid type: integer `4402`, expected a string

The ballot style builder refuses a custom SAML address that is not text
    [Tags]    scope:event.presentation.custom_urls
    the event    presentation.custom_urls.saml    4403    invalid type: integer `4403`, expected a string

The ballot style builder refuses an unknown support materials policy
    [Tags]    scope:event.presentation.materials
    the event    presentation.materials.policy    "robot-materials"    unknown variant `robot-materials`, expected one of `off`, `optional`, `mandatory_for_voting`

The ballot style builder refuses an unknown countdown policy
    [Tags]    scope:event.presentation.voting_portal_countdown_policy
    the event    presentation.voting_portal_countdown_policy    {"policy": "robot-countdown"}    unknown variant `robot-countdown`, expected one of `NO_COUNTDOWN`, `COUNTDOWN`, `COUNTDOWN_WITH_ALERT`

The ballot style builder refuses a negative countdown lead time
    [Tags]    scope:event.presentation.voting_portal_countdown_policy
    the event    presentation.voting_portal_countdown_policy    {"policy": "COUNTDOWN", "countdown_anticipation_secs": -4404}    invalid value: integer `-4404`, expected u64

The ballot style builder refuses a countdown alert time written as words
    [Tags]    scope:event.presentation.voting_portal_countdown_policy
    the event    presentation.voting_portal_countdown_policy    {"policy": "COUNTDOWN_WITH_ALERT", "countdown_alert_anticipation_secs": "robot-a-minute"}    invalid type: string "robot-a-minute", expected u64

The ballot style builder refuses an unknown language detection policy
    [Tags]    scope:presentation.language_conf
    the event    presentation.language_conf    {"enabled_language_codes": ["en"], "default_language_code": "en", "language_detection_policy": "robot-detect"}    unknown variant `robot-detect`, expected `browser-detect` or `force-default`

The ballot style builder refuses offered languages given as one text
    [Tags]    scope:presentation.language_conf
    the event    presentation.language_conf    {"enabled_language_codes": "robot-en", "default_language_code": "en"}    invalid type: string "robot-en", expected a sequence

The ballot style builder refuses a default language that is not text
    [Tags]    scope:presentation.language_conf
    the event    presentation.language_conf    {"enabled_language_codes": ["en"], "default_language_code": 4405}    invalid type: integer `4405`, expected a string

The ballot style builder refuses a candidate disabled flag that is not yes or no
    [Tags]    scope:candidate.presentation
    candidate Alice    presentation.is_disabled    "robot-yes-disabled"    invalid type: string "robot-yes-disabled", expected a boolean

The ballot style builder refuses a candidate category list flag that is not yes or no
    [Tags]    scope:candidate.presentation
    candidate Alice    presentation.is_category_list    "robot-yes-category"    invalid type: string "robot-yes-category", expected a boolean

The ballot style builder refuses a candidate explicit blank flag that is not yes or no
    [Tags]    scope:candidate.presentation
    candidate Alice    presentation.is_explicit_blank    "robot-yes-blank"    invalid type: string "robot-yes-blank", expected a boolean

The ballot style builder refuses a candidate explicit invalid flag that is not yes or no
    [Tags]    scope:candidate.presentation
    candidate Alice    presentation.is_explicit_invalid    "robot-yes-invalid"    invalid type: string "robot-yes-invalid", expected a boolean

The ballot style builder refuses a candidate write-in flag that is not yes or no
    [Tags]    scope:candidate.presentation
    candidate Alice    presentation.is_write_in    "robot-yes-write-in"    invalid type: string "robot-yes-write-in", expected a boolean

The ballot style builder refuses a candidate position written as words
    [Tags]    scope:candidate.presentation
    candidate Alice    presentation.sort_order    "robot-first"    invalid type: string "robot-first", expected i64

The ballot style builder refuses a candidate position with a fraction
    [Tags]    scope:candidate.presentation
    candidate Alice    presentation.sort_order    1.5    invalid type: floating point `1.5`, expected i64

The ballot style builder refuses candidate names that are not translations
    [Tags]    scope:candidate.presentation
    candidate Alice    presentation.i18n    "robot-candidate-title"    invalid type: string "robot-candidate-title", expected a map

The ballot style builder refuses candidate links given as one text
    [Tags]    scope:candidate.presentation
    candidate Alice    presentation.urls    "robot-link"    invalid type: string "robot-link", expected a sequence

The ballot style builder refuses a candidate link without an address
    [Tags]    scope:candidate.presentation.urls
    candidate Alice    presentation.urls    [{"title": "robot-no-address", "is_image": false}]    missing field `url`

The ballot style builder refuses a candidate link without the image flag
    [Tags]    scope:candidate.presentation.urls
    candidate Alice    presentation.urls    [{"url": "https://example.invalid/robot/no-flag"}]    missing field `is_image`

The ballot style builder refuses a candidate link image flag that is not yes or no
    [Tags]    scope:candidate.presentation.urls
    candidate Alice    presentation.urls    [{"url": "https://example.invalid/robot/x", "is_image": "robot-yes-image"}]    invalid type: string "robot-yes-image", expected a boolean

The ballot style builder refuses a candidate link kind that is not text
    [Tags]    scope:candidate.presentation.urls
    candidate Alice    presentation.urls    [{"url": "https://example.invalid/robot/x", "kind": 4406, "is_image": false}]    invalid type: integer `4406`, expected a string

The ballot style builder refuses a candidate link title that is not text
    [Tags]    scope:candidate.presentation.urls
    candidate Alice    presentation.urls    [{"url": "https://example.invalid/robot/x", "title": 4407, "is_image": false}]    invalid type: integer `4407`, expected a string
