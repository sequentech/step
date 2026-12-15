# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Texts, addresses and grouped settings of an election event, from import to the
...              published ballot. The configured events in configured-events.json are imported once
...              and published; each case reads one setting back. Import, storage and publication
...              contracts only: what a voter sees is the portal family's concern. Receipts, time
...              zones and lifecycle policies are OVCS settings (product:ovcs); the browser tab icon
...              and title are release 10.1 settings (product:release-10.1).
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
    [Tags]    scope:event.presentation    product:release-10.1
    Then in event A the stored event setting "presentation.favicon_url" should be "https://example.invalid/robot/favicon-a.ico"
    And in event A the published ballot style setting "election_event_presentation.favicon_url" should be "https://example.invalid/robot/favicon-a.ico"

Without a browser tab icon the published ballot names none
    [Tags]    scope:event.presentation    product:release-10.1
    Then in event B the published ballot style setting "election_event_presentation.favicon_url" should be null

The published ballot keeps the browser tab title
    [Tags]    scope:event.presentation    product:release-10.1
    Then in event A the stored event setting "presentation.page_title" should be "Robot contract event A"
    And in event A the published ballot style setting "election_event_presentation.page_title" should be "Robot contract event A"

Without a browser tab title the published ballot names none
    [Tags]    scope:event.presentation    product:release-10.1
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
    [Documentation]    The OVCS ballot style has no automatic recount field (sequent-core
    ...                src/ballot.rs:1339, ElectionEventPresentation); the only reader is the tally sheet import
    ...                (harvest/src/routes/tally_sheets.rs:680), through
    ...                sequent-core/src/types/hasura/core.rs:120-129. Storage contract only.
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
    ...                (sequent-core/src/types/hasura/core.rs:120-129) treats any code it does not know
    ...                as disabled. Storage contract only.
    [Tags]    scope:event.presentation
    Then in event G the stored event setting "presentation.automatic_recount_policy" should be "robot-sometimes"
    And in event G the published ballot style has no "election_event_presentation.automatic_recount_policy" setting

The published ballot keeps disabled receipts with an unlimited check period
    [Tags]    scope:event.presentation.receipts    scope:event.presentation    product:ovcs
    Then in event A the stored event setting "presentation.receipts" should be {"policy": "disabled", "checks_period_policy": "unlimited"}
    And in event A the published ballot style setting "election_event_presentation.receipts" should be {"policy": "disabled", "checks_period_policy": "unlimited", "checks_available_until": null}

The published ballot keeps a ballot check period that ends on a date
    [Tags]    scope:event.presentation.receipts    product:ovcs
    Then in event B the published ballot style setting "election_event_presentation.receipts" should be {"policy": "disabled", "checks_period_policy": "until-date", "checks_available_until": "2030-01-01T00:00:00+00:00"}

Without receipt settings the published ballot names none
    [Tags]    scope:event.presentation.receipts    product:ovcs
    Then in event D the published ballot style has no "election_event_presentation.receipts" setting

The published ballot keeps the configured time zones with logs in the primary one
    [Tags]    scope:event.presentation.timezones    scope:event.presentation    product:ovcs
    Then in event A the stored event setting "presentation.timezones" should be {"configured": ["Europe/Madrid", "UTC"], "primary": "Europe/Madrid", "logs": "primary"}
    And in event A the published ballot style setting "election_event_presentation.timezones" should be {"configured": ["Europe/Madrid", "UTC"], "primary": "Europe/Madrid", "logs": "primary"}

The published ballot keeps logs in each election's time zone
    [Tags]    scope:event.presentation.timezones    product:ovcs
    Then in event B the published ballot style setting "election_event_presentation.timezones" should be {"configured": ["UTC"], "primary": "UTC", "logs": "election"}

Without time zones the published ballot names none
    [Tags]    scope:event.presentation.timezones    product:ovcs
    Then in event D the published ballot style setting "election_event_presentation.timezones" should be null

The published ballot keeps initialization per post and refuses unsigned scheduled closes
    [Tags]    scope:event.presentation.lifecycle_policies    scope:event.presentation    product:ovcs
    Then in event A the stored event setting "presentation.lifecycle_policies" should be {"initialization_scope": "post", "unsigned_scheduled_close": "refuse"}
    And in event A the published ballot style setting "election_event_presentation.lifecycle_policies" should be {"initialization_scope": "post", "unsigned_scheduled_close": "refuse"}

The published ballot keeps initialization per event and runs unsigned scheduled closes as the system
    [Tags]    scope:event.presentation.lifecycle_policies    product:ovcs
    Then in event B the published ballot style setting "election_event_presentation.lifecycle_policies" should be {"initialization_scope": "event", "unsigned_scheduled_close": "run-as-system"}

The published ballot keeps initialization per post and country
    [Tags]    scope:event.presentation.lifecycle_policies    product:ovcs
    Then in event C the published ballot style setting "election_event_presentation.lifecycle_policies.initialization_scope" should be "post-and-country"

Without lifecycle policies the published ballot names none
    [Tags]    scope:event.presentation.lifecycle_policies    product:ovcs
    Then in event D the published ballot style setting "election_event_presentation.lifecycle_policies" should be null
