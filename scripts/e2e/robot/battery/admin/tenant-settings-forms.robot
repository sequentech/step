# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    The tenant administrator edits the tenant's settings in the admin portal's
...              Settings screen, in a real browser: Look & Feel
...              (admin-portal src/resources/Settings/SettingsLookAndFeel.tsx:117-163), Integrations
...              (SettingsIntegrations.tsx:111-141) and Languages (SettingsLanguages.tsx:164-225). Each
...              case opens the screen from the Settings menu entry, saves through it, leaves it and
...              opens it again, and reads the tenant row the product
...              stored; the teardown puts the tenant back as it was.
Resource         admin-forms.resource
Library          ../event/EventContracts.py
Test Setup       Sign in with the tenant settings kept
Test Teardown    Close the admin session and restore the tenant
Suite Teardown   The sign-in code step is back to its normal mode
Test Timeout     10 minutes
Test Tags        lane-browser    layer:admin-authoring    nightly

*** Keywords ***
Sign in with the tenant settings kept
    The current tenant settings are kept to be restored
    The administrator signs in to the admin portal

Close the admin session and restore the tenant
    Run Keyword And Ignore Error    the admin browser session is closed
    Restore the tenant settings

*** Test Cases ***
The tenant administrator sets the tenant logo in the look and feel settings
    [Tags]    pr    scope:tenant.theme
    When the tenant administrator opens the look and feel settings
    And the administrator writes "https://example.invalid/robot/tenant-admin-logo.png" in "annotations.logo_url"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show "https://example.invalid/robot/tenant-admin-logo.png" for "annotations.logo_url"
    And the stored tenant annotations setting "logo_url" should be "https://example.invalid/robot/tenant-admin-logo.png"
    And a screenshot of the edited field named tenant-logo-saved is saved

The tenant administrator sets the tenant style sheet in the look and feel settings
    [Tags]    scope:tenant.theme
    When the tenant administrator opens the look and feel settings
    And the administrator writes ".robot-tenant-admin { color: #345678; }" in "annotations.css"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show ".robot-tenant-admin { color: #345678; }" for "annotations.css"
    And the stored tenant annotations setting "css" should be ".robot-tenant-admin { color: #345678; }"

The tenant administrator sets the help links in the look and feel settings
    [Tags]    scope:tenant.settings
    When the tenant administrator opens the look and feel settings
    And the administrator writes "[{"url": "https://example.invalid/robot/admin-help", "title": "Robot admin help"}]" in "settings.help_links"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show the JSON [{"url": "https://example.invalid/robot/admin-help", "title": "Robot admin help"}] for "settings.help_links"
    And the stored tenant settings setting "help_links" should be [{"url": "https://example.invalid/robot/admin-help", "title": "Robot admin help"}]

The tenant administrator sets the Google API key in the integration settings
    [Documentation]    release-10.1 binds the key input to settings.gapi_key and stores the parsed JSON
    ...                there (SettingsIntegrations.tsx:73-85, :111-116). OVCS has no settings.gapi_key
    ...                input: its gapi_key_input goes to the set_google_service_account_key action.
    [Tags]    scope:tenant.settings    product:release-10.1
    When the tenant administrator opens the integrations settings
    And the administrator writes "{"type": "service_account", "client_email": "robot-admin@example.invalid"}" in "settings.gapi_key"
    And the administrator saves the form
    Then the stored tenant settings setting "gapi_key" should be {"type": "service_account", "client_email": "robot-admin@example.invalid"}

The tenant administrator sets the Google API account email in the integration settings
    [Documentation]    Integrations clears its inputs after saving. The tenant record keeps
    ...                the submitted address even though the reopened input is empty.
    [Tags]    scope:tenant.settings
    When the tenant administrator opens the integrations settings
    And the administrator writes "robot-admin@example.invalid" in "settings.gapi_email"
    Then the form should show "robot-admin@example.invalid" for "settings.gapi_email"
    When the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show "" for "settings.gapi_email"
    And the stored tenant settings setting "gapi_email" should be "robot-admin@example.invalid"

The tenant administrator offers French in the language settings
    [Tags]    scope:tenant.settings
    Given the tenant administrator saves the tenant settings setting "language_conf" as {"enabled_language_codes": ["en"], "default_language_code": "en"}
    When the tenant administrator opens the languages settings
    And the tenant administrator turns the language "fr" on
    And the administrator leaves the form and opens it again
    Then the language "fr" should be on in the settings
    And the stored tenant settings setting "language_conf.enabled_language_codes" should be ["en", "fr"]

The tenant administrator makes French the default language in the language settings
    [Tags]    scope:tenant.settings
    Given the tenant administrator saves the tenant settings setting "language_conf" as {"enabled_language_codes": ["en", "fr"], "default_language_code": "en", "language_detection_policy": "browser-detect"}
    When the tenant administrator opens the languages settings
    And the tenant administrator chooses "fr" for the setting labelled "Default Language"
    And the administrator leaves the form and opens it again
    Then the tenant setting labelled "Default Language" should show "fr"
    And the stored tenant settings setting "language_conf.default_language_code" should be "fr"
    And the stored tenant settings setting "language_conf.enabled_language_codes" should be ["en", "fr"]

The tenant administrator forces the default language in the language settings
    [Tags]    scope:presentation.language_conf
    Given the tenant administrator saves the tenant settings setting "language_conf" as {"enabled_language_codes": ["en"], "default_language_code": "en", "language_detection_policy": "browser-detect"}
    When the tenant administrator opens the languages settings
    And the tenant administrator chooses "force-default" for the setting labelled "Language Detection Policy"
    And the administrator leaves the form and opens it again
    Then the tenant setting labelled "Language Detection Policy" should show "force-default"
    And the stored tenant settings setting "language_conf.language_detection_policy" should be "force-default"

The tenant administrator lets the browser choose the language in the language settings
    [Tags]    scope:presentation.language_conf
    Given the tenant administrator saves the tenant settings setting "language_conf" as {"enabled_language_codes": ["en"], "default_language_code": "en", "language_detection_policy": "force-default"}
    When the tenant administrator opens the languages settings
    And the tenant administrator chooses "browser-detect" for the setting labelled "Language Detection Policy"
    And the administrator leaves the form and opens it again
    Then the tenant setting labelled "Language Detection Policy" should show "browser-detect"
    And the stored tenant settings setting "language_conf.language_detection_policy" should be "browser-detect"

The tenant administrator sets the time zone of the tenant logs in the language settings
    [Documentation]    OVCS-only: the Languages tab saves the picked zone at once (SettingsLanguages.tsx:134-144, :217-223).
    [Tags]    pr    scope:tenant.settings    product:ovcs
    Given the tenant administrator saves the tenant settings setting "logs_timezone" as "Europe/Madrid"
    When the tenant administrator opens the languages settings
    And the tenant administrator picks the time zone Asia/Tokyo in "Timezone for tenant logs"
    And the administrator leaves the form and opens it again
    Then the time zone field "Timezone for tenant logs" should show Asia/Tokyo
    And the stored tenant settings setting "logs_timezone" should be "Asia/Tokyo"

An English administrator sees the tenant's own name for the languages tab
    [Tags]    scope:tenant.settings
    [Setup]    The current tenant settings are kept to be restored
    Given the tenant administrator saves the tenant settings setting "i18n" as {"en":{"adminPortal:electionTypeScreen.tabs.languages":"Council translations"}}
    When the administrator signs in to the admin portal
    Then the tenant settings should offer a tab named "Council translations"
