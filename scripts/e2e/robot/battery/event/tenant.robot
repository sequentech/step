# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Tenant settings and look and feel, saved the way the admin portal's Settings pages
...              save them: the tenant administrator's own token updates the tenant row through
...              Hasura, merging one setting into the stored settings. Each case reads the value back
...              as the same administrator and the teardown restores the tenant as it was. Admin
...              authoring and storage contracts: on release only the admin portal (and, for the
...              Google API settings, the meeting service) reads these values.
Library          ../common/BatteryElection.py
Library          EventContracts.py
Test Teardown    Restore the tenant settings
Test Template    The tenant setting is saved
Test Tags        lane-stack    admin-authoring    layer:admin-authoring

*** Keywords ***
The tenant setting is saved
    [Arguments]    ${column}    ${setting}    ${value}
    When the tenant administrator saves the tenant ${column} setting "${setting}" as ${value}
    Then the stored tenant ${column} setting "${setting}" should be ${value}

*** Test Cases ***    COLUMN    SETTING    VALUE
The stored tenant keeps text messages enabled
    [Tags]    scope:tenant.settings
    settings    sms    true
The stored tenant keeps text messages disabled
    [Tags]    scope:tenant.settings
    settings    sms    false
The stored tenant keeps email enabled
    [Tags]    scope:tenant.settings
    settings    mail    true
The stored tenant keeps email disabled
    [Tags]    scope:tenant.settings
    settings    mail    false
The stored tenant keeps help links with translated titles
    [Tags]    scope:tenant.settings
    settings    help_links    [{"url": "https://example.invalid/robot/help", "title": "Robot help", "i18n": {"fr": {"title": "Aide robot"}}}]
The stored tenant keeps an empty help link list
    [Tags]    scope:tenant.settings
    settings    help_links    []
The stored tenant keeps its interface text overrides
    [Tags]    scope:tenant.settings
    settings    i18n    {"en": {"robot.contract.text": "Robot interface text"}, "fr": {"robot.contract.text": "Texte robot"}}
The stored tenant keeps English and French as its languages
    [Tags]    scope:tenant.settings
    settings    language_conf    {"enabled_language_codes": ["en", "fr"], "default_language_code": "en", "language_detection_policy": "browser-detect"}
The stored tenant keeps a scheduled date
    [Tags]    scope:tenant.settings
    settings    schedules    [{"id": "robot-schedule-1", "date": "2026-12-31T10:00:00.000Z", "name": "Robot schedule"}]
The stored tenant keeps its scheduled date identifiers
    [Tags]    scope:tenant.settings
    settings    schedulesIds    ["robot-schedule-1"]
The stored tenant keeps an empty scheduled date identifier list
    [Tags]    scope:tenant.settings
    settings    schedulesIds    []
The stored tenant keeps a synthetic Google API key object
    [Tags]    scope:tenant.settings
    settings    gapi_key    {"type": "service_account", "client_email": "robot@example.invalid"}
The stored tenant keeps the Google API account email
    [Tags]    scope:tenant.settings
    settings    gapi_email    "robot@example.invalid"
The stored tenant keeps the logo address
    [Tags]    scope:tenant.theme
    annotations    logo_url    "https://example.invalid/robot/tenant-logo.png"
The stored tenant keeps the style sheet
    [Tags]    scope:tenant.theme
    annotations    css    ".robot-tenant { color: #654321; }"
The stored tenant keeps an empty style sheet
    [Tags]    scope:tenant.theme
    annotations    css    ""
