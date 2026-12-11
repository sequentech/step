# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Texts, addresses and grouped settings of an election event, from import to the
...              published ballot. The configured events in configured-events.json are imported once
...              and published; each case reads one setting back. Import, storage and publication
...              contracts only: what a voter sees is the portal family's concern.
Library          ../common/BatteryElection.py
Library          EventContracts.py
Test Timeout     10 minutes
Test Tags        lane-stack    contract    layer:import-persistence-publication-contract

*** Test Cases ***
The published ballot keeps the event title and alias in every language
    [Tags]    scope:event.presentation
    Then in event A the stored event setting "presentation.i18n" should be {"en": {"name": "Contract event A", "alias": "Event A"}, "fr": {"name": "Événement A"}}
    And in event A the published ballot style setting "election_event_presentation.i18n" should be {"en": {"name": "Contract event A", "alias": "Event A"}, "fr": {"name": "Événement A"}}

The published ballot keeps the custom style sheet
    [Tags]    scope:event.presentation
    Then in event A the stored event setting "presentation.css" should be ".robot-contract-a { color: #123456; }"
    And in event A the published ballot style setting "election_event_presentation.css" should be ".robot-contract-a { color: #123456; }"

The published ballot keeps an empty style sheet empty
    [Tags]    scope:event.presentation
    Then in event B the stored event setting "presentation.css" should be ""
    And in event B the published ballot style setting "election_event_presentation.css" should be ""

The published ballot keeps the logo address
    [Tags]    scope:event.presentation
    Then in event A the stored event setting "presentation.logo_url" should be "https://example.invalid/robot/logo-a.png"
    And in event A the published ballot style setting "election_event_presentation.logo_url" should be "https://example.invalid/robot/logo-a.png"

Without a logo the published ballot names none
    [Tags]    scope:event.presentation
    Then in event B the stored event has no "presentation.logo_url" setting
    And in event B the published ballot style setting "election_event_presentation.logo_url" should be null

The published ballot keeps the browser tab icon address
    [Tags]    scope:event.presentation
    Then in event A the stored event setting "presentation.favicon_url" should be "https://example.invalid/robot/favicon-a.ico"
    And in event A the published ballot style setting "election_event_presentation.favicon_url" should be "https://example.invalid/robot/favicon-a.ico"

Without a browser tab icon the published ballot names none
    [Tags]    scope:event.presentation
    Then in event B the published ballot style setting "election_event_presentation.favicon_url" should be null

The published ballot keeps the browser tab title
    [Tags]    scope:event.presentation
    Then in event A the stored event setting "presentation.page_title" should be "Robot contract event A"
    And in event A the published ballot style setting "election_event_presentation.page_title" should be "Robot contract event A"

Without a browser tab title the published ballot names none
    [Tags]    scope:event.presentation
    Then in event B the published ballot style setting "election_event_presentation.page_title" should be null

The published ballot keeps the address after voting
    [Tags]    scope:event.presentation
    Then in event A the stored event setting "presentation.redirect_finish_url" should be "https://example.invalid/robot/finished"
    And in event A the published ballot style setting "election_event_presentation.redirect_finish_url" should be "https://example.invalid/robot/finished"

Without a page after voting the published ballot names none
    [Tags]    scope:event.presentation
    Then in event B the published ballot style setting "election_event_presentation.redirect_finish_url" should be null

The published ballot keeps the kiosk address after voting
    [Tags]    scope:event.presentation
    Then in event A the stored event setting "presentation.kiosk_redirect_finish_url" should be "https://example.invalid/robot/kiosk-finished"
    And in event A the published ballot style setting "election_event_presentation.kiosk_redirect_finish_url" should be "https://example.invalid/robot/kiosk-finished"

Without a kiosk page after voting the published ballot names none
    [Tags]    scope:event.presentation
    Then in event B the published ballot style setting "election_event_presentation.kiosk_redirect_finish_url" should be null

The published ballot keeps support materials off
    [Tags]    scope:event.presentation.materials    scope:event.presentation
    Then in event A the stored event setting "presentation.materials" should be {"policy": "off"}
    And in event A the published ballot style setting "election_event_presentation.materials" should be {"policy": "off"}

The published ballot keeps support materials optional
    [Tags]    scope:event.presentation.materials
    Then in event B the stored event setting "presentation.materials.policy" should be "optional"
    And in event B the published ballot style setting "election_event_presentation.materials.policy" should be "optional"

The published ballot keeps support materials mandatory for voting
    [Tags]    scope:event.presentation.materials
    Then in event C the stored event setting "presentation.materials.policy" should be "mandatory_for_voting"
    And in event C the published ballot style setting "election_event_presentation.materials.policy" should be "mandatory_for_voting"

Without support materials the published ballot names none
    [Tags]    scope:event.presentation.materials
    Then in event D the published ballot style setting "election_event_presentation.materials" should be null

The published ballot requests no countdown
    [Tags]    scope:event.presentation.voting_portal_countdown_policy    scope:event.presentation
    Then in event A the stored event setting "presentation.voting_portal_countdown_policy" should be {"policy": "NO_COUNTDOWN"}
    And in event A the published ballot style setting "election_event_presentation.voting_portal_countdown_policy" should be {"policy": "NO_COUNTDOWN", "countdown_anticipation_secs": null, "countdown_alert_anticipation_secs": null}

The published ballot requests a countdown with zero anticipation
    [Tags]    scope:event.presentation.voting_portal_countdown_policy
    Then in event B the published ballot style setting "election_event_presentation.voting_portal_countdown_policy" should be {"policy": "COUNTDOWN", "countdown_anticipation_secs": 0, "countdown_alert_anticipation_secs": 0}

The published ballot requests a countdown with an alert an hour ahead
    [Tags]    scope:event.presentation.voting_portal_countdown_policy
    Then in event C the stored event setting "presentation.voting_portal_countdown_policy" should be {"policy": "COUNTDOWN_WITH_ALERT", "countdown_anticipation_secs": 3600, "countdown_alert_anticipation_secs": 60}
    And in event C the published ballot style setting "election_event_presentation.voting_portal_countdown_policy" should be {"policy": "COUNTDOWN_WITH_ALERT", "countdown_anticipation_secs": 3600, "countdown_alert_anticipation_secs": 60}

Without a countdown policy the published ballot names none
    [Tags]    scope:event.presentation.voting_portal_countdown_policy
    Then in event D the published ballot style setting "election_event_presentation.voting_portal_countdown_policy" should be null

The published ballot keeps the custom sign-in, enrollment and SAML addresses
    [Tags]    scope:event.presentation.custom_urls    scope:event.presentation
    Then in event A the stored event setting "presentation.custom_urls" should be {"login": "https://example.invalid/robot/login", "enrollment": "https://example.invalid/robot/enroll", "saml": "https://example.invalid/robot/saml"}
    And in event A the published ballot style setting "election_event_presentation.custom_urls.login" should be "https://example.invalid/robot/login"
    And in event A the published ballot style setting "election_event_presentation.custom_urls.enrollment" should be "https://example.invalid/robot/enroll"
    And in event A the published ballot style setting "election_event_presentation.custom_urls.saml" should be "https://example.invalid/robot/saml"

The published ballot carries no custom address when none is set
    [Tags]    scope:event.presentation.custom_urls
    Then in event B the stored event setting "presentation.custom_urls" should be {}
    And in event B the published ballot style setting "election_event_presentation.custom_urls" should be {"login": null, "enrollment": null, "saml": null}

The published ballot keeps the results website policy written as text
    [Tags]    scope:event.presentation    scope:event.presentation.results_website
    Then in event A the stored event setting "presentation.results_website.status" should be "enabled"
    And in event A the published ballot style setting "election_event_presentation.results_website.status" should be "enabled"
    And in event A the published ballot style setting "election_event_presentation.results_website.access" should be "authenticated"
    And in event A the published ballot style setting "election_event_presentation.results_website.visibility_scope" should be "area_based"

The published ballot carries a results website object as text with the same values
    [Tags]    scope:event.presentation.results_website
    Then in event B the stored event setting "presentation.results_website" should be {"status": "disabled", "access": "public", "visibility_scope": "full_event"}
    And in event B the published ballot style setting "election_event_presentation.results_website" should be "{\\"access\\":\\"public\\",\\"status\\":\\"disabled\\",\\"visibility_scope\\":\\"full_event\\"}"

The published ballot keeps the language settings as a whole
    [Tags]    scope:event.presentation    scope:presentation.language_conf
    Then in event A the stored event setting "presentation.language_conf" should be {"enabled_language_codes": ["en", "fr"], "default_language_code": "fr", "language_detection_policy": "force-default"}
    And in event A the published ballot style setting "election_event_presentation.language_conf" should be {"enabled_language_codes": ["en", "fr"], "default_language_code": "fr", "language_detection_policy": "force-default"}

The published ballot lists two enabled languages
    [Tags]    scope:presentation.language_conf
    Then in event A the published ballot style setting "election_event_presentation.language_conf.enabled_language_codes" should be ["en", "fr"]

The published ballot lists one enabled language
    [Tags]    scope:presentation.language_conf
    Then in event B the published ballot style setting "election_event_presentation.language_conf.enabled_language_codes" should be ["en"]

The published ballot names French as the default language
    [Tags]    scope:presentation.language_conf
    Then in event A the published ballot style setting "election_event_presentation.language_conf.default_language_code" should be "fr"

The published ballot names English as the default language
    [Tags]    scope:presentation.language_conf
    Then in event B the published ballot style setting "election_event_presentation.language_conf.default_language_code" should be "en"

The published ballot requests the forced default language
    [Tags]    scope:presentation.language_conf
    Then in event A the published ballot style setting "election_event_presentation.language_conf.language_detection_policy" should be "force-default"

The published ballot requests browser language detection
    [Tags]    scope:presentation.language_conf
    Then in event B the published ballot style setting "election_event_presentation.language_conf.language_detection_policy" should be "browser-detect"

Without language settings the published ballot names none
    [Tags]    scope:presentation.language_conf
    Then in event D the published ballot style setting "election_event_presentation.language_conf" should be null

The published ballot keeps the telephone voting annotations as text
    [Documentation]    The annotation is stored and published unchanged in the data an IVR service would receive. Nothing reached or was used by a telephone system.
    [Tags]    scope:event.annotations    scope:event
    Then in event A the stored event setting "annotations" should be {"ivr:config": "{\\"flow\\":[{\\"phase\\":\\"auth\\"},{\\"phase\\":\\"ballot_loop\\"}]}", "ivr:prompts": "{\\"en\\":{\\"greeting\\":\\"Welcome to the synthetic election\\"}}", "ivr:phone-number": "+1 555 0100"}
    And in event A the published ballot style setting "election_event_annotations.ivr:config" should be "{\\"flow\\":[{\\"phase\\":\\"auth\\"},{\\"phase\\":\\"ballot_loop\\"}]}"
    And in event A the published ballot style setting "election_event_annotations.ivr:prompts" should be "{\\"en\\":{\\"greeting\\":\\"Welcome to the synthetic election\\"}}"
    And in event A the published ballot style setting "election_event_annotations.ivr:phone-number" should be "+1 555 0100"

The published ballot keeps an empty telephone number empty
    [Documentation]    The annotation is stored and published unchanged in the data an IVR service would receive. Nothing reached or was used by a telephone system.
    [Tags]    scope:event.annotations
    Then in event B the stored event setting "annotations.ivr:phone-number" should be ""
    And in event B the published ballot style setting "election_event_annotations" should be {"ivr:phone-number": ""}

The stored event keeps automatic recount enabled and the published ballot leaves it out
    [Documentation]    The release ballot style has no automatic recount field (sequent-core
    ...                src/ballot.rs:1177, ElectionEventPresentation); the only reader is the tally sheet import
    ...                (harvest/src/routes/tally_sheets.rs:602), through
    ...                sequent-core/src/types/hasura/core.rs:118-127. Storage contract only.
    [Tags]    scope:event.presentation
    Then in event A the stored event setting "presentation.automatic_recount_policy" should be "enabled"
    And in event A the published ballot style has no "election_event_presentation.automatic_recount_policy" setting

The stored event keeps automatic recount disabled and the published ballot leaves it out
    [Documentation]    See the case above: storage contract only.
    [Tags]    scope:event.presentation
    Then in event B the stored event setting "presentation.automatic_recount_policy" should be "disabled"
    And in event B the published ballot style has no "election_event_presentation.automatic_recount_policy" setting

The import keeps an unlisted automatic recount code in the stored event
    [Documentation]    The import does not check this value: it is stored as written and its reader
    ...                (sequent-core/src/types/hasura/core.rs:118-127) treats any code it does not know
    ...                as disabled. Storage contract only.
    [Tags]    scope:event.presentation
    Then in event G the stored event setting "presentation.automatic_recount_policy" should be "robot-sometimes"
    And in event G the published ballot style has no "election_event_presentation.automatic_recount_policy" setting
